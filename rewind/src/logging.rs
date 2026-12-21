//! Logs to the terminal and to a daily file in `%LOCALAPPDATA%\rewind\logs`.

use std::env;
use std::path::PathBuf;

use anyhow::Context;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, fmt};

/// Starts logging, and has FFmpeg describe its errors. `RUST_LOG` changes the level. Lines reach the file from a
/// background thread, so logging never holds up the capture. Keep the returned
/// guard until the program ends, or the last lines are lost.
pub fn start() -> anyhow::Result<WorkerGuard> {
    // Without this, every error from FFmpeg is an empty text.
    ffmpeg_next::init()?;
    let folder = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA isn't set")?;
    let folder = PathBuf::from(folder).join("rewind").join("logs");
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("rewind")
        .filename_suffix("log")
        .build(&folder)
        .with_context(|| format!("can't write logs to {}", folder.display()))?;
    let (file, guard) = tracing_appender::non_blocking(file);

    let level = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(level)
        .with(fmt::layer().with_writer(std::io::stderr).with_target(false))
        .with(fmt::layer().with_writer(file).with_ansi(false))
        .init();
    Ok(guard)
}
