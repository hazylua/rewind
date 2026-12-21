//! Command-line options shared by the recorder and the zero-copy test.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use rewind_core::settings::Settings;

use crate::config;
use crate::encode::HandOff;
use crate::recording::{Report, Request, record};

#[derive(Debug, PartialEq, Eq)]
struct Options {
    window: String,
    output: PathBuf,
    seconds: Option<u64>,
    config: Option<PathBuf>,
}

/// Runs a recording described by command-line options and prints the result.
pub fn record_from_options(
    options: impl Iterator<Item = String>,
    default_seconds: u64,
    hand_off: HandOff,
) -> anyhow::Result<()> {
    let options = parse(options)?;
    let settings = load_settings(options.config)?;
    let request = Request {
        window: options.window,
        duration: Duration::from_secs(options.seconds.unwrap_or(default_seconds)),
        output: options.output,
        hand_off,
    };
    let report = record(&settings, &request)?;
    print_report(&report, &request);
    Ok(())
}

fn load_settings(path: Option<PathBuf>) -> anyhow::Result<Settings> {
    match path.or_else(config::default_path) {
        Some(path) => Ok(config::load(&path)?),
        None => Ok(Settings::default()),
    }
}

fn print_report(report: &Report, request: &Request) {
    println!("Saved {}", request.output.display());
    println!("Encoder: {} ({:?})", report.encoder, request.hand_off);
    println!("Frames delivered by Windows: {}", report.delivered);
    println!("Left out by the frame-rate cap: {}", report.capped);
    println!("Lost because the encoder was behind: {}", report.lost);
    println!("Written to the file: {}", report.written);
}

fn parse(mut options: impl Iterator<Item = String>) -> anyhow::Result<Options> {
    let (mut window, mut output, mut seconds, mut config) = (None, None, None, None);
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
            "--config" => config = Some(PathBuf::from(value()?)),
            _ => bail!("unknown option {name}"),
        }
    }
    Ok(Options {
        window: window.context("--window \"part of the title\" is required")?,
        output: output.context("--out file.mp4 is required")?,
        seconds,
        config,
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
        let options = parse_text("--out a.mp4 --seconds 10 --window game").unwrap();
        assert_eq!(
            options,
            Options {
                window: "game".to_owned(),
                output: PathBuf::from("a.mp4"),
                seconds: Some(10),
                config: None
            }
        );
    }

    #[test]
    fn explains_what_is_missing_or_wrong() {
        for (text, expected) in [
            ("--out a.mp4", "--window"),
            ("--window game", "--out"),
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
