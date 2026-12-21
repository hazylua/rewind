//! Checks that the sound of a recording fits its pictures. `framecounter --click`
//! clicks with every 60th frame, and each click has to be within one frame of it.

use std::env;
use std::path::PathBuf;

use anyhow::{Context, bail};
use rewind::frame_check::{RecordedFrame, read_clicks, read_frames};
use rewind_core::frame_pattern::CLICK_FRAMES;
use rewind_core::time::Ticks;

/// One frame of `framecounter`.
const LIMIT: f64 = 1000.0 / 60.0;

fn main() -> anyhow::Result<()> {
    ffmpeg_next::init()?;
    let path = env::args_os().nth(1).map(PathBuf::from).context("usage: check_sound <file>")?;
    let flashes = flashes(&read_frames(&path)?);
    let clicks = read_clicks(&path)?;
    println!("Flashes: {}, clicks: {}", flashes.len(), clicks.len());

    let mut offsets = Vec::new();
    for flash in &flashes {
        let nearest = clicks.iter().map(|click| *click - *flash).min_by_key(|gap| gap.0.abs());
        // The first and the last may have been cut off.
        if let Some(gap) = nearest.filter(|gap| gap.0.abs() < Ticks::from_millis(400).0) {
            offsets.push(gap.as_millis_f64());
            let (seconds, gap) = (flash.as_millis_f64() / 1000.0, gap.as_millis_f64());
            println!("Frame at {seconds:.4} s, click {gap:+.1} ms");
        }
    }
    let (Some(first), Some(last)) = (offsets.first(), offsets.last()) else {
        bail!("no click belongs to a frame: is this a recording of framecounter --click?");
    };
    println!("Clicks after their frame: first {first:.1} ms, last {last:.1} ms");
    let lowest = offsets.iter().copied().fold(f64::MAX, f64::min);
    let highest = offsets.iter().copied().fold(f64::MIN, f64::max);
    println!("All {}: {lowest:.1} to {highest:.1} ms", offsets.len());
    if offsets.len() + 2 < flashes.len() {
        bail!("{} flashes have no click", flashes.len() - offsets.len());
    }
    if lowest < -LIMIT || highest > LIMIT {
        bail!("sound and picture are more than one frame apart");
    }
    Ok(())
}

/// When each frame that clicks was first shown.
fn flashes(frames: &[RecordedFrame]) -> Vec<Ticks> {
    let mut flashes = Vec::new();
    let mut before = None;
    for frame in frames {
        if frame.number != before
            && before.is_some()
            && frame.number.is_some_and(|number| number % CLICK_FRAMES == 0)
        {
            flashes.push(frame.shown_at);
        }
        before = frame.number;
    }
    flashes
}
