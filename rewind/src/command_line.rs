//! Command-line options shared by the app and the zero-copy test.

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

/// Runs a recording described by command-line options and prints the result.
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
        output: options.output.context("--out file.mp4 is required")?,
        require_zero_copy,
    };
    let report = record(&settings, &request)?;
    print_report(&report, &request);
    Ok(())
}

/// Fills the buffer as described by command-line options, until Enter is pressed.
pub fn buffer_from_options(options: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let options = parse(options)?;
    ensure!(options.output.is_none(), "--out is only for `rewind record`");
    let (settings, config) = load_settings(options.config)?;
    let duration = options.seconds.map(Duration::from_secs);
    println!("Press Enter in this window to stop.");
    let stopped = enter_pressed()?;
    let report = if options.no_window {
        let view = Arc::new(BufferView::new(|| {}));
        let controls = Controls { stop: stopped, changes: never() };
        let wanted = Wanted::Title(options.window);
        buffer::run(&settings, &wanted, Earlier::Continue, duration, &controls, &view)?
    } else {
        let first = First::Record(options.window, duration);
        match app::run(Launch { settings, config, stop: stopped, first })? {
            Some(report) => report,
            None => bail!("the recorder crashed"),
        }
    };
    print_buffer_report(&report);
    Ok(())
}

/// Opens the window, where the user chooses what to record. With `--background` only
/// the icon beside the clock shows, until the program chosen last time opens.
pub fn open(options: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let mut first = First::Choose;
    for option in options {
        ensure!(option == "--background", "unknown option {option}");
        first = First::Wait;
    }
    let (settings, config) = load_settings(None)?;
    if let Some(report) = app::run(Launch { settings, config, stop: enter_pressed()?, first })? {
        print_buffer_report(&report);
    }
    Ok(())
}

/// Receives once Enter is pressed. Stays silent without a terminal to press Enter in.
fn enter_pressed() -> io::Result<Receiver<()>> {
    let (sender, receiver) = bounded(1);
    thread::Builder::new().name("terminal".to_owned()).spawn(move || {
        if io::stdin().read_line(&mut String::new()).is_ok_and(|bytes| bytes > 0) {
            // Fails if the recording has ended by itself.
            let _delivered = sender.send(());
        }
        // Dropping the sender only makes the receiver silent.
    })?;
    Ok(receiver)
}

fn print_buffer_report(report: &buffer::Report) {
    let kept = &report.kept;
    println!("Frames delivered by Windows: {}", report.delivered);
    println!("Left out by the frame-rate cap: {}", report.capped);
    println!("Lost because the encoder was behind: {}", report.lost);
    println!("New pictures: {}", report.pictures);
    println!("Repeats of the picture before: {}", report.repeats);
    println!(
        "In the buffer: {:.1} s in {} segments, {:.1} MB",
        kept.recorded.as_millis_f64() / 1000.0,
        kept.segments,
        kept.bytes as f64 / 1e6
    );
    for clip in &kept.clips {
        println!("Saved {}", clip.display());
    }
}

/// The settings, and the file they belong in.
fn load_settings(path: Option<PathBuf>) -> anyhow::Result<(Settings, Option<PathBuf>)> {
    match path.or_else(config::default_path) {
        Some(path) => Ok((config::load(&path)?, Some(path))),
        None => Ok((Settings::default(), None)),
    }
}

fn print_report(report: &Report, request: &Request) {
    println!("Saved {}", request.output.display());
    println!("Encoder: {} ({:?})", report.encoder, report.hand_off);
    println!("Frames delivered by Windows: {}", report.delivered);
    println!("Left out by the frame-rate cap: {}", report.capped);
    println!("Lost because the encoder was behind: {}", report.lost);
    println!("Written to the file: {}", report.written);
}

fn parse(mut options: impl Iterator<Item = String>) -> anyhow::Result<Options> {
    let (mut window, mut output, mut seconds, mut config) = (None, None, None, None);
    let mut no_window = false;
    while let Some(name) = options.next() {
        let mut value = || options.next().with_context(|| format!("{name} needs a value"));
        match name.as_str() {
            "--window" => window = Some(value()?),
            "--out" => output = Some(PathBuf::from(value()?)),
            "--seconds" => {
                let text = value()?;
                let number = text.parse().ok().filter(|seconds| *seconds > 0);
                seconds = Some(
                    number.with_context(|| format!("--seconds {text} isn't a positive number"))?,
                );
            }
            "--no-window" => no_window = true,
            "--config" => config = Some(PathBuf::from(value()?)),
            _ => bail!("unknown option {name}"),
        }
    }
    Ok(Options {
        window: window.context("--window \"part of the title\" is required")?,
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
