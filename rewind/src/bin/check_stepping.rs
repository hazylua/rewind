use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use anyhow::{Context, bail, ensure};
use crossbeam_channel::{Receiver, bounded, never};
use rewind::buffer::{self, BufferView, Controls, Earlier, Segments};
use rewind::capture::Wanted;
use rewind::game_check::game_settings;
use rewind::logging;
use rewind::review::{Command, Picture, Review, Screen};
use rewind_core::frame_pattern;
use rewind_core::frame_sequence::faults;
use rewind_core::placement::Size;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;

const LONGEST_STEP: Duration = Duration::from_secs(5);
const KEY_REPEAT: Duration = Duration::from_millis(33);
const HELD_STEPS: usize = 600;
const JUMPS: usize = 100;
const SCATTER_STRIDE: usize = 7919;
const UNSCALED: Size = Size { width: 8192, height: 8192 };

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    let mut options = env::args().skip(1);
    let seconds = options.next().map_or(Ok(60), |seconds| seconds.parse());
    let seconds = seconds.context("usage: check_stepping [seconds] [title for game capture]")?;
    let game = options.next();

    let folder = env::temp_dir().join(format!("rewind-check-stepping-{}", std::process::id()));
    let settings = if game.is_some() { game_settings() } else { Settings::default() };
    let settings = Settings { buffer_folder: Some(folder.clone()), ..settings };
    let title = game.unwrap_or_else(|| "framecounter".to_owned());
    let view = Arc::new(BufferView::new(|| {}));
    println!("Recording {title} for {seconds} s");
    let duration = Some(Duration::from_secs(seconds));
    let controls = Controls { stop: never(), changes: never() };
    let wanted = Wanted::Title(title);
    let report = buffer::run(&settings, &wanted, Earlier::Delete, duration, &controls, &view)?;
    ensure!(report.lost == 0, "{} frames were lost while recording", report.lost);

    let segments = view.segments();
    let (changed, changes) = bounded(1);
    let review = Review::start(&view, move || {
        let _already_awake = changed.try_send(());
    })?;
    let checker = Checker { review, changes, pictures: pictures(&segments) };
    let result = checker.run();
    drop((checker, view));
    let is_removed = (0..50).any(|_| {
        thread::sleep(Duration::from_millis(20));
        fs::remove_dir_all(&folder).is_ok()
    });
    if !is_removed {
        eprintln!("{} is left over", folder.display());
    }
    result
}

fn pictures(segments: &Segments) -> Vec<(Ticks, u64)> {
    let frames = segments.iter().flat_map(|segment| &segment.index.frames);
    frames.filter(|frame| !frame.repeat).map(|frame| (frame.at, frame.number)).collect()
}

struct Checker {
    review: Review,
    changes: Receiver<()>,
    pictures: Vec<(Ticks, u64)>,
}

impl Checker {
    fn run(&self) -> anyhow::Result<()> {
        self.review.send(Command::Resize(UNSCALED));
        self.review.send(Command::SetVisible(true));
        let last = self.pictures.len().checked_sub(1).context("nothing was recorded")?;
        println!("{} new pictures in the buffer", self.pictures.len());

        let first = self.jump(0)?;
        let mut forwards = vec![first];
        forwards.extend(self.walk("Forwards, one at a time", 1..=last, true, Duration::ZERO)?);
        let found = faults(&forwards);
        ensure!(found.is_empty(), "stepping forwards: {found:?}");

        let mut backwards = vec![forwards[last]];
        let held = last.saturating_sub(HELD_STEPS);
        backwards.extend(self.walk(
            "Backwards, key held",
            (held..last).rev(),
            false,
            KEY_REPEAT,
        )?);
        backwards.extend(self.walk(
            "Backwards, at once",
            (0..held).rev(),
            false,
            Duration::ZERO,
        )?);
        backwards.reverse();
        ensure!(backwards == forwards, "stepping backwards shows other pictures than forwards");

        for jump in 0..JUMPS {
            let to = jump * SCATTER_STRIDE % self.pictures.len();
            let shown = self.jump(to)?;
            ensure!(
                shown == forwards[to],
                "a jump to {to} shows {shown:?}, not {:?}",
                forwards[to]
            );
        }
        println!("Every number was shown once, in order, in both directions.");
        println!("{JUMPS} jumps showed the same pictures as the steps.");
        Ok(())
    }

    fn walk(
        &self,
        name: &str,
        pictures: impl Iterator<Item = usize>,
        forward: bool,
        pause: Duration,
    ) -> anyhow::Result<Vec<Option<u32>>> {
        let (mut numbers, mut times) = (Vec::new(), Vec::new());
        for picture in pictures {
            let pressed = Instant::now();
            self.review.send(Command::Step { forward, pressed });
            let shown = self.wait_for(picture)?;
            let took = pressed.elapsed();
            times.push(took.as_secs_f64() * 1000.0);
            numbers.push(drawn_number(&shown));
            thread::sleep(pause.saturating_sub(took));
        }
        print_times(name, times);
        Ok(numbers)
    }

    fn jump(&self, to: usize) -> anyhow::Result<Option<u32>> {
        self.review.send(Command::Show { time: self.pictures[to].0, exact: true });
        Ok(drawn_number(&*self.wait_for(to)?))
    }

    fn wait_for(&self, picture: usize) -> anyhow::Result<Arc<Picture>> {
        let (at, number) = self.pictures[picture];
        let end = Instant::now() + LONGEST_STEP;
        loop {
            let Screen { picture, error, .. } = self.review.screen();
            if let Some(picture) = picture.filter(|shown| (shown.at, shown.number) == (at, number))
            {
                return Ok(picture);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("picture {number} never appeared ({error:?})");
            }
            let _timed_out = self.changes.recv_timeout(left);
        }
    }
}

fn drawn_number(picture: &Picture) -> Option<u32> {
    let width = picture.size.width as usize;
    let row = picture.size.height.checked_sub(frame_pattern::SAMPLE_HEIGHT)? as usize;
    let pixels = picture.rgba.get(row * width * 4..(row + 1) * width * 4)?;
    let green: Vec<_> = pixels.as_chunks::<4>().0.iter().map(|pixel| pixel[1]).collect();
    frame_pattern::read(&green)
}

fn print_times(name: &str, mut times: Vec<f64>) {
    if times.is_empty() {
        return;
    }
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    let over = |limit: f64| times.iter().filter(|time| **time > limit).count();
    println!(
        "{name}: {} steps, median {:.1} ms, p95 {:.1} ms, longest {:.1} ms; {} over 16 ms, {} over 150 ms",
        times.len(),
        at(0.5),
        at(0.95),
        at(1.0),
        over(16.0),
        over(150.0)
    );
}
