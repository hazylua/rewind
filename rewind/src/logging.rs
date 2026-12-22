use std::env;
use std::path::PathBuf;

use anyhow::Context;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, fmt};

use crate::messages::message;

pub fn start() -> anyhow::Result<WorkerGuard> {
    ffmpeg_next::init()?;
    let folder = env::var_os("LOCALAPPDATA")
        .with_context(|| message!("app.missingVariable", name = "LOCALAPPDATA"))?;
    let folder = PathBuf::from(folder).join("rewind").join("logs");
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("rewind")
        .filename_suffix("log")
        .build(&folder)
        .with_context(|| message!("logs.cantWrite", path = folder.display()))?;
    let (file, guard) = tracing_appender::non_blocking(file);

    let level = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(level)
        .with(fmt::layer().with_writer(std::io::stderr).with_target(false))
        .with(fmt::layer().with_writer(file).with_ansi(false))
        .init();
    Ok(guard)
}
