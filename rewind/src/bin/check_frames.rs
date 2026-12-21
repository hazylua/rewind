//! Checks a recording, or a folder of buffer segments, of `framecounter` for lost frames: every number has to be
//! there, in order. Repeats are counted but aren't an error. Some Windows
//! versions deliver a frame on every monitor refresh, changed or not, so a
//! 144 Hz monitor shows each number two or three times.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::{Context, bail};
use rewind::frame_check::{RecordedFrame, read_frames};
use rewind_core::frame_sequence::{Fault, faults};

fn main() -> anyhow::Result<()> {
    // Its errors have no text otherwise.
    ffmpeg_next::init()?;
    let path =
        env::args_os().nth(1).map(PathBuf::from).context("usage: check_frames <file or folder>")?;
    let mut frames = Vec::new();
    for file in files(&path)? {
        let decoded = read_frames(&file);
        frames.extend(decoded.with_context(|| format!("can't decode {}", file.display()))?);
    }
    print_summary(&frames);

    let numbers: Vec<_> = frames.iter().map(|frame| frame.number).collect();
    if numbers.iter().all(Option::is_none) {
        bail!("no frame numbers found: is this a recording of framecounter?");
    }
    let (repeats, losses): (Vec<_>, Vec<_>) =
        faults(&numbers).into_iter().partition(|fault| matches!(fault, Fault::Repeated(_)));
    println!("Repeats: {}", repeats.len());
    for fault in &losses {
        println!("{}", describe(*fault));
    }
    if !losses.is_empty() {
        bail!("{} faults", losses.len());
    }
    println!("No number is missing, unreadable or out of order.");
    Ok(())
}

/// The file itself, or the segments in a folder from oldest to newest.
fn files(path: &Path) -> io::Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.to_owned()]);
    }
    let mut segments = Vec::new();
    for entry in fs::read_dir(path)? {
        let file = entry?.path();
        if file.extension().is_some_and(|extension| extension == "ts") {
            segments.push(file);
        }
    }
    segments.sort();
    Ok(segments)
}

fn print_summary(frames: &[RecordedFrame]) {
    println!("Frames: {}", frames.len());
    let mut numbers = frames.iter().filter_map(|frame| frame.number);
    if let Some(first) = numbers.next() {
        println!("Numbers: {first} to {}", numbers.next_back().unwrap_or(first));
    }
    let gaps = frames.windows(2).map(|pair| (pair[1].shown_at - pair[0].shown_at).as_millis_f64());
    if let Some((shortest, longest)) =
        gaps.map(|gap| (gap, gap)).reduce(|(low, high), (gap, _)| (low.min(gap), high.max(gap)))
    {
        println!("Time between frames: {shortest:.2} to {longest:.2} ms");
    }
}

fn describe(fault: Fault) -> String {
    match fault {
        Fault::Missing { first, last } if first == last => format!("Missing: {first}"),
        Fault::Missing { first, last } => format!("Missing: {first} to {last}"),
        Fault::Repeated(number) => format!("Repeated: {number}"),
        Fault::Backward { after, found } => format!("Out of order: {found} after {after}"),
        Fault::Unreadable { position } => format!("Unreadable: frame {position} of the file"),
    }
}
