use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::{env, fs, thread};

use anyhow::{Context, bail, ensure};
use crossbeam_channel::never;
use rewind_core::frame_pattern;
use rewind_core::frame_sequence::{Fault, faults};
use rewind_core::placement::{Size, encoded_size, place};
use rewind_core::settings::{CaptureMethod, OutputScale, Settings};
use rewind_core::time::Ticks;
use windows_capture::monitor::Monitor;
use windows_capture::window::Window;

use crate::buffer::{self, BufferView, Controls, Earlier};
use crate::capture::{self, CaptureCounters, Method, Received, Wanted};
use crate::ffi::d3d::{Gpu, Nv12Converter, Nv12Planes, Nv12Readback};
use crate::frame_check::{files, read_frames};

const PATIENCE: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(500);
const BLUE: [u8; 3] = [79, 178, 102];
const TOLERANCE: u8 = 3;

const STOPS: usize = 8;
const RECORDED: Duration = Duration::from_secs(6);

pub struct Seen {
    pub number: Option<u32>,
    pub at: Ticks,
    pub is_blue: bool,
    pub size: Size,
}

pub struct Outcome {
    pub seen: Vec<Seen>,
    pub presented: u32,
    pub lost: u64,
    pub printed: String,
}

pub struct TestGame {
    child: Child,
    output: BufReader<ChildStdout>,
    window: Window,
}

impl TestGame {
    fn start(options: &str) -> anyhow::Result<Self> {
        Self::start_with_title(options, "rewind-test-game")
    }

    fn start_with_title(options: &str, title: &str) -> anyhow::Result<Self> {
        let program = env::current_exe()?.with_file_name("test-game.exe");
        let mut child = Command::new(&program)
            .args(options.split_whitespace())
            .args(["--title", title])
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("can't start {}", program.display()))?;
        let mut output = BufReader::new(child.stdout.take().context("no output")?);
        let mut line = String::new();
        output.read_line(&mut line)?;
        let window: usize =
            line.trim().strip_prefix("window=").context("no window number")?.parse()?;
        Ok(Self { child, output, window: Window::from_raw_hwnd(window as *mut _) })
    }

    fn finish(mut self) -> anyhow::Result<String> {
        let mut printed = String::new();
        self.output.read_to_string(&mut printed)?;
        let ended = self.child.wait()?;
        let printed_on_one_line = printed.split_whitespace().collect::<Vec<_>>().join(" ");
        ensure!(ended.success(), "the test game crashed: {ended}, {printed_on_one_line}");
        ensure!(!printed.contains("=false"), "the test game failed: {printed_on_one_line}");
        Ok(printed)
    }
}

pub fn game_settings() -> Settings {
    Settings {
        capture_method: CaptureMethod::Game,
        game_capture_accepted: true,
        ..Settings::default()
    }
}

pub fn refusal(options: &str, adapter: Option<&str>) -> anyhow::Result<String> {
    let game = TestGame::start(options)?;
    let gpu = Gpu::open(&Monitor::primary()?, adapter)?;
    let method = capture::choose_method(&gpu, game.window, &game_settings(), PATIENCE);
    game.finish()?;
    match method {
        Method::WindowInstead(refusal) => Ok(refusal.to_string()),
        _ => bail!("the game was not refused"),
    }
}

pub fn record(options: &str, adapter: Option<&str>) -> anyhow::Result<Outcome> {
    let game = TestGame::start(options)?;
    match watch(&game, adapter, None) {
        Ok(seen) => finish(game, seen),
        Err(error) => Err(game.finish().err().unwrap_or(error)),
    }
}

pub fn cut_off(options: &str, adapter: Option<&str>) -> anyhow::Result<String> {
    let game = TestGame::start(options)?;
    let watched = watch(&game, adapter, None);
    game.finish()?;
    match watched {
        Err(error) if error.is::<capture::Error>() => Ok(error.to_string()),
        Err(error) => Err(error),
        Ok((seen, lost)) => bail!("{} frames and {lost} lost, but no refusal", seen.len()),
    }
}

pub fn record_twice(options: &str, adapter: Option<&str>) -> anyhow::Result<Outcome> {
    let game = TestGame::start(options)?;
    let (first, _) = watch(&game, adapter, Some(60))?;
    ensure!(first.len() == 60, "the first of two recordings has {} frames", first.len());
    thread::sleep(QUIET);
    let seen = watch(&game, adapter, None)?;
    finish(game, seen)
}

pub fn record_often(options: &str, adapter: Option<&str>) -> anyhow::Result<Outcome> {
    let game = TestGame::start(options)?;
    for _ in 0..STOPS {
        let (frames, _) = watch(&game, adapter, Some(20))?;
        ensure!(frames.len() == 20, "a recording has {} frames", frames.len());
    }
    let seen = watch(&game, adapter, None)?;
    finish(game, seen)
}

pub fn fill_buffer(options: &str, adapter: Option<&str>) -> anyhow::Result<buffer::Report> {
    let folder = env::temp_dir().join(format!("rewind-game-check-{}", std::process::id()));
    let title = format!("rewind-test-game-{}", std::process::id());
    let game = TestGame::start_with_title(options, &title)?;
    let settings = Settings {
        buffer_folder: Some(folder.clone()),
        save_hotkey: "Ctrl+Alt+Shift+F11".to_owned(),
        capture_adapter: adapter.map(str::to_owned),
        audio: false,
        ..game_settings()
    };
    let view = Arc::new(BufferView::new(|| {}));
    let controls = Controls { stop: never(), changes: never() };
    let wanted = Wanted::Title(title);
    let report =
        buffer::run(&settings, &wanted, Earlier::Delete, Some(RECORDED), &controls, &view)?;
    game.finish()?;
    let problems = view.status().problems;
    let mut numbers = Vec::new();
    for file in files(&folder)? {
        numbers.extend(read_frames(&file)?.into_iter().map(|frame| frame.number));
    }
    fs::remove_dir_all(&folder)?;
    let gaps: Vec<_> =
        faults(&numbers).into_iter().filter(|fault| !matches!(fault, Fault::Repeated(_))).collect();
    let first = &gaps[..gaps.len().min(4)];
    ensure!(first.is_empty(), "{} faults: {first:?}, {report:?}", gaps.len());
    ensure!(!numbers.is_empty(), "nothing was recorded: {report:?}");
    let explained = problems.iter().find(|problem| problem.contains("game capture"));
    ensure!(explained.is_none(), "{explained:?}");
    Ok(report)
}

fn finish(game: TestGame, (seen, lost): (Vec<Seen>, u64)) -> anyhow::Result<Outcome> {
    let printed = game.finish()?;
    let presented = printed
        .lines()
        .find_map(|line| line.strip_prefix("presented="))
        .context("no number of presented frames")?
        .parse()?;
    Ok(Outcome { seen, presented, lost, printed })
}

fn watch(
    game: &TestGame,
    adapter: Option<&str>,
    limit: Option<usize>,
) -> anyhow::Result<(Vec<Seen>, u64)> {
    let gpu = Gpu::open(&Monitor::primary()?, adapter)?;
    let settings = game_settings();
    let method = capture::choose_method(&gpu, game.window, &settings, PATIENCE);
    let size = capture::captured_size(game.window, &method);
    let link = match method {
        Method::Game(link) => link,
        Method::WindowInstead(refusal) => return Err(capture::Error::Game(refusal).into()),
        Method::Window | Method::WindowUntilFrames(_) => bail!("no frames from the hook"),
    };
    let size = size?;
    let mut reader = (size, PixelReader::new(&gpu, size)?);
    let counters = Arc::new(CaptureCounters::default());
    let (recording, frames) =
        capture::start(&gpu, game.window, Some(link), &settings, Arc::clone(&counters))?;
    let mut seen = Vec::new();
    while limit.is_none_or(|limit| seen.len() < limit) {
        let frame = match frames.wait(PATIENCE) {
            Received::Frame(frame) => frame,
            Received::Ended => break,
            Received::Nothing => bail!("no frame for {PATIENCE:?}"),
        };
        let size = frame.texture.size;
        if reader.0 != size {
            reader = (size, PixelReader::new(&gpu, size)?);
        }
        let (number, is_blue) = reader.1.read(&frame)?;
        seen.push(Seen { number, at: frame.captured_at, is_blue, size });
        frames.recycle(frame);
    }
    recording.stop()?;
    Ok((seen, counters.lost.load(Ordering::Relaxed)))
}

struct PixelReader {
    converter: Nv12Converter,
    readback: Nv12Readback,
    size: Size,
}

impl PixelReader {
    fn new(gpu: &Gpu, size: Size) -> anyhow::Result<Self> {
        let size = encoded_size(size, OutputScale::Full);
        let converter = Nv12Converter::new(gpu, size)?;
        Ok(Self { readback: converter.create_readback()?, converter, size })
    }

    fn read(&mut self, frame: &capture::CapturedFrame) -> anyhow::Result<(Option<u32>, bool)> {
        let Size { width, height } = self.size;
        let placement = place(frame.texture.size, self.size);
        let read = |planes: Nv12Planes| {
            let row = (height - frame_pattern::SAMPLE_HEIGHT) as usize * planes.stride;
            let number = frame_pattern::read(&planes.luma[row..row + width as usize]);
            let (x, y) = (width as usize / 2, height as usize / 2);
            let luma = planes.luma[y * planes.stride + x];
            let chroma = y / 2 * planes.stride + x / 2 * 2;
            let colour = [luma, planes.chroma[chroma], planes.chroma[chroma + 1]];
            let is_close = |(one, other): (u8, u8)| one.abs_diff(other) <= TOLERANCE;
            (number, colour.into_iter().zip(BLUE).all(is_close))
        };
        Ok(self.converter.convert_to_memory(&frame.texture, placement, &mut self.readback, read)?)
    }
}
