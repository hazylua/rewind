//! Checks a recording of `framecounter` for lost frames: every number has to be
//! there, in order. Repeats are counted but aren't an error. Some Windows
//! versions deliver a frame on every monitor refresh, changed or not, so a
//! 144 Hz monitor shows each number two or three times.

use std::env;
use std::path::PathBuf;

use anyhow::{Context, bail};
use rewind::frame_check::{RecordedFrame, read_frames};
use rewind_core::frame_sequence::{Fault, faults};

fn main() -> anyhow::Result<()> {
    let path =
        env::args_os().nth(1).map(PathBuf::from).context("usage: check_frames <file.mp4>")?;
    let frames = read_frames(&path).with_context(|| format!("can't decode {}", path.display()))?;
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
