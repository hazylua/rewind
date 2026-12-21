//! A segment's index as text, so that a buffer can be used again after a crash. The
//! video file alone has neither the exact times nor which frames are repeats.

use std::fmt::Write;

use crate::index::{AudioRange, FrameEntry, SegmentIndex};
use crate::time::Ticks;

/// Changes whenever older text can't be read any more.
const HEADER: &str = "rewind segment 1";

/// `bytes` is the size of the video file.
pub fn to_text(index: &SegmentIndex, bytes: u64) -> String {
    let mut text = format!("{HEADER}\n{bytes} {} {}\n", index.start.0, index.end.0);
    let audio = index.audio.unwrap_or(AudioRange { first_sample: 0, packets: 0 });
    // Writing to a string can't fail.
    let _ = writeln!(text, "{} {}", audio.first_sample, audio.packets);
    for frame in &index.frames {
        let (keyframe, repeat) = (u8::from(frame.keyframe), u8::from(frame.repeat));
        let _ = writeln!(text, "{} {} {keyframe} {repeat}", frame.at.0, frame.number);
    }
    text.push_str("end\n");
    text
}

/// The index and the size of the video file. `None` if the text isn't complete.
pub fn from_text(text: &str) -> Option<(SegmentIndex, u64)> {
    let mut lines = text.strip_suffix("end\n")?.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let [bytes, start, end] = numbers(lines.next()?)?;
    let [first_sample, packets] = numbers(lines.next()?)?;
    let frame = |line| {
        let [at, number, keyframe, repeat] = numbers(line)?;
        Some(FrameEntry {
            at: Ticks(at),
            number: number.try_into().ok()?,
            keyframe: keyframe == 1,
            repeat: repeat == 1,
        })
    };
    let frames: Vec<FrameEntry> = lines.map(frame).collect::<Option<_>>()?;
    let in_order = frames.windows(2).all(|pair| pair[0].at < pair[1].at);
    if !in_order || !frames.first()?.keyframe {
        return None;
    }
    let packets = packets.try_into().ok()?;
    let audio = (packets > 0).then_some(AudioRange { first_sample, packets });
    let index = SegmentIndex { start: Ticks(start), end: Ticks(end), frames, audio };
    Some((index, bytes.try_into().ok()?))
}

fn numbers<const COUNT: usize>(line: &str) -> Option<[i64; COUNT]> {
    let numbers: Vec<i64> = line.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(audio: Option<AudioRange>) -> SegmentIndex {
        let entry = |at, number, keyframe, repeat| FrameEntry { at, number, keyframe, repeat };
        SegmentIndex {
            start: Ticks(100),
            end: Ticks(900),
            frames: vec![
                entry(Ticks(100), 7, true, false),
                entry(Ticks(233), 7, false, true),
                entry(Ticks(401), 8, false, false),
            ],
            audio,
        }
    }

    #[test]
    fn reads_back_what_it_wrote() {
        for audio in [None, Some(AudioRange { first_sample: -5, packets: 94 })] {
            let index = index(audio);
            assert_eq!(from_text(&to_text(&index, 1234)), Some((index, 1234)));
        }
    }

    #[test]
    fn refuses_text_that_was_cut_off_anywhere() {
        let text = to_text(&index(None), 1234);
        for length in 0..text.len() {
            assert_eq!(from_text(&text[..length]), None, "{length}");
        }
        assert_eq!(from_text(&text.replace("segment 1", "segment 2")), None);
        assert_eq!(from_text(&text.replace("233", "433")), None);
    }
}
