use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::{io, thread};

use anyhow::{Context, bail, ensure};
use crossbeam_channel::{Receiver, bounded, never};
use rewind_core::settings::Settings;

use crate::app::{First, Launch};
use crate::buffer::{BufferView, Controls, Earlier};
use crate::capture::Wanted;
use crate::messages::message;
use crate::recording::{Report, Request, record};
use crate::{app, buffer, config};

#[derive(Debug, PartialEq, Eq)]
struct Options {
    window: String,
    output: Option<PathBuf>,
    seconds: Option<u64>,
    config: Option<PathBuf>,
    no_window: bool,
}

pub fn usage() -> &'static str {
    message!("terminal.usage")
}

pub fn failure_text(error: &anyhow::Error) -> String {
    message!("app.cantGoOn", error = format!("{error:#}"))
}

pub fn record_from_options(
    options: impl Iterator<Item = String>,
    default_seconds: u64,
    require_zero_copy: bool,
) -> anyhow::Result<()> {
    let options = parse(options)?;
    let (settings, _) = load_settings(options.config)?;
    let request = Request {
        window: options.window,
        duration: Duration::from_secs(options.seconds.unwrap_or(default_seconds)),
        output: options.output.context(message!("terminal.outRequired"))?,
        require_zero_copy,
    };
    let report = record(&settings, &request)?;
    print_report(&report, &request);
    Ok(())
}

pub fn buffer_from_options(options: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let options = parse(options)?;
    ensure!(options.output.is_none(), message!("terminal.outOnlyForRecord"));
    let (settings, config) = load_settings(options.config)?;
    let duration = options.seconds.map(Duration::from_secs);
    println!("{}", message!("terminal.pressEnter"));
    let stopped = enter_pressed()?;
    let report = if options.no_window {
        let view = Arc::new(BufferView::new(|| {}));
        let controls = Controls { stop: stopped, changes: never() };
        let wanted = Wanted::Title(options.window);
        buffer::run(&settings, &wanted, Earlier::Continue, duration, &controls, &view)?
    } else {
        let first = First::Record(options.window, duration);
        match app::run(Launch { settings, config, stop: stopped, first, updated_from: None })? {
            Some(report) => report,
            None => bail!(message!("terminal.recorderCrashed")),
        }
    };
    print_buffer_report(&report);
    Ok(())
}

pub fn open(options: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let (first, updated_from) = parse_open(options)?;
    let (settings, config) = load_settings(None)?;
    let stop = enter_pressed()?;
    if let Some(report) = app::run(Launch { settings, config, stop, first, updated_from })? {
        print_buffer_report(&report);
    }
    Ok(())
}

fn parse_open(
    mut options: impl Iterator<Item = String>,
) -> anyhow::Result<(First, Option<String>)> {
    let (mut first, mut updated_from) = (First::Choose, None);
    while let Some(name) = options.next() {
        match name.as_str() {
            "--background" => first = First::Wait,
            "--continue" => first = First::Continue,
            "--updated-from" => {
                let version = options.next();
                let missing = || message!("terminal.valueMissing", name = name);
                updated_from = Some(version.with_context(missing)?);
            }
            _ => bail!(message!("terminal.unknownOption", name = name)),
        }
    }
    Ok((first, updated_from))
}

fn enter_pressed() -> io::Result<Receiver<()>> {
    let (sender, receiver) = bounded(1);
    thread::Builder::new().name("terminal".to_owned()).spawn(move || {
        if io::stdin().read_line(&mut String::new()).is_ok_and(|bytes| bytes > 0) {
            let _delivered = sender.send(());
        }
    })?;
    Ok(receiver)
}

fn print_buffer_report(report: &buffer::Report) {
    let kept = &report.kept;
    println!("{}", message!("terminal.delivered", frames = report.delivered));
    println!("{}", message!("terminal.capped", frames = report.capped));
    println!("{}", message!("terminal.lost", frames = report.lost));
    println!("{}", message!("terminal.pictures", frames = report.pictures));
    println!("{}", message!("terminal.repeats", frames = report.repeats));
    let size = message!(
        "terminal.bufferSize",
        seconds = format!("{:.1}", kept.recorded.as_millis_f64() / 1000.0),
        segments = kept.segments,
        megabytes = format!("{:.1}", kept.bytes as f64 / 1e6)
    );
    println!("{size}");
    for clip in &kept.clips {
        println!("{}", message!("clips.saved", name = clip.display()));
    }
}

fn load_settings(path: Option<PathBuf>) -> anyhow::Result<(Settings, Option<PathBuf>)> {
    match path.or_else(config::default_path) {
        Some(path) => Ok((config::load(&path)?, Some(path))),
        None => Ok((Settings::default(), None)),
    }
}

fn print_report(report: &Report, request: &Request) {
    println!("{}", message!("clips.saved", name = request.output.display()));
    let hand_off = format!("{:?}", report.hand_off);
    println!("{}", message!("terminal.encoder", name = report.encoder, handOff = hand_off));
    println!("{}", message!("terminal.delivered", frames = report.delivered));
    println!("{}", message!("terminal.capped", frames = report.capped));
    println!("{}", message!("terminal.lost", frames = report.lost));
    println!("{}", message!("terminal.written", frames = report.written));
    if let Some(reason) = &report.not_game {
        println!("{reason}");
    }
}

fn parse(mut options: impl Iterator<Item = String>) -> anyhow::Result<Options> {
    let (mut window, mut output, mut seconds, mut config) = (None, None, None, None);
    let mut no_window = false;
    while let Some(name) = options.next() {
        let mut value =
            || options.next().with_context(|| message!("terminal.valueMissing", name = name));
        match name.as_str() {
            "--window" => window = Some(value()?),
            "--out" => output = Some(PathBuf::from(value()?)),
            "--seconds" => {
                let text = value()?;
                let number = text.parse().ok().filter(|seconds| *seconds > 0);
                seconds =
                    Some(number.with_context(|| message!("terminal.notPositive", text = text))?);
            }
            "--no-window" => no_window = true,
            "--config" => config = Some(PathBuf::from(value()?)),
            _ => bail!(message!("terminal.unknownOption", name = name)),
        }
    }
    Ok(Options {
        window: window.context(message!("terminal.windowRequired"))?,
        output,
        seconds,
        config,
        no_window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_text(text: &str) -> anyhow::Result<Options> {
        parse(text.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn reads_options_in_any_order() {
        let options = parse_text("--out a.mp4 --no-window --seconds 10 --window game").unwrap();
        assert_eq!(
            options,
            Options {
                window: "game".to_owned(),
                output: Some(PathBuf::from("a.mp4")),
                seconds: Some(10),
                config: None,
                no_window: true,
            }
        );
    }

    #[test]
    fn opens_again_after_an_update() {
        let open = |text: &str| parse_open(text.split_whitespace().map(str::to_owned));
        assert!(matches!(open("").unwrap(), (First::Choose, None)));
        assert!(matches!(open("--background").unwrap(), (First::Wait, None)));
        let (first, from) = open("--updated-from 0.3.0 --continue").unwrap();
        assert!(matches!(first, First::Continue) && from.as_deref() == Some("0.3.0"));
        assert!(open("--updated-from").is_err());
        assert!(open("--fast").is_err());
    }

    #[test]
    fn each_command_checks_the_output_option() {
        let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
        let record = record_from_options(words("--window game").into_iter(), 1, false);
        assert!(record.unwrap_err().to_string().contains("--out"));
        let buffer = buffer_from_options(words("--window game --out a.mp4").into_iter());
        assert!(buffer.unwrap_err().to_string().contains("--out"));
    }

    #[test]
    fn explains_what_is_missing_or_wrong() {
        for (text, expected) in [
            ("--out a.mp4", "--window"),
            ("--window", "needs a value"),
            ("--window game --out a.mp4 --seconds 0", "positive"),
            ("--window game --out a.mp4 --seconds soon", "positive"),
            ("--fast", "unknown option"),
        ] {
            let error = parse_text(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text}: {error}");
        }
    }
}
