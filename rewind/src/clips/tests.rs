use std::time::Instant;

use ffmpeg_next::codec::Parameters;
use rewind_core::index::SegmentIndex;
use rewind_core::ring::Segment;

use super::*;
use crate::buffer::test_segments::{encode_video, write_segments};
use crate::buffer::{BufferView, Clip as Copied, Part, StreamFormats, save_clip};
use crate::encode::AudioEncoder;
use crate::review::{Command, Playback, Review, Screen};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rewind-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        for _ in 0..50 {
            if fs::remove_dir_all(&self.0).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

const TITLE: &str = "Test: The Game";

fn save_test_clip(folder: &Folder) -> (PathBuf, Vec<Segment>) {
    let buffer = folder.0.join("buffer");
    fs::create_dir_all(&buffer).unwrap();
    let (video, packets) = encode_video();
    let mut audio = AudioEncoder::new().unwrap();
    let formats = StreamFormats { video: Parameters::from(&video), audio: audio.parameters() };
    let mut segments = write_segments(&buffer, &video, &mut audio, packets);
    let mut number = 0;
    for (position, frame) in segments.iter_mut().flat_map(|s| &mut s.index.frames).enumerate() {
        frame.repeat = position % 4 == 3;
        number += u64::from(!frame.repeat);
        frame.number = number - 1;
    }
    let part = |segment: &Segment| Part {
        id: segment.id,
        file: buffer.join(format!("segment-{:08}.ts", segment.id)),
        index: segment.index.clone(),
        frames: 0..segment.index.frames.len(),
    };
    let clip = Copied {
        title: TITLE.to_owned(),
        start: segments[0].index.start,
        end: segments[segments.len() - 1].index.end,
        parts: segments.iter().map(part).collect(),
        formats,
        lead: None,
    };
    (save_clip(&clip, &folder.0.join("clips")).unwrap(), segments)
}

fn frames(segments: &[Segment]) -> Vec<rewind_core::index::FrameEntry> {
    segments
        .iter()
        .flat_map(|Segment { index: SegmentIndex { frames, .. }, .. }| frames)
        .copied()
        .collect()
}

fn wait_for(review: &Review, what: &str, reached: impl Fn(&Screen) -> bool) -> Screen {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let screen = review.screen();
        if reached(&screen) {
            return screen;
        }
        assert!(Instant::now() < end, "{what}: at {:?}, {:?}", screen.position, screen.error);
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_clip_opens_with_the_frames_it_was_saved_with() {
    let folder = Folder::new("clip-open");
    let (path, recorded) = save_test_clip(&folder);
    let (_, opened) = open(&path).unwrap();
    assert_eq!(frames(&opened), frames(&recorded));
    assert!(opened.len() > 1);
    let end = opened[opened.len() - 1].index.end;
    let expected = recorded[recorded.len() - 1].index.end;
    assert!((end - expected).as_millis_f64().abs() < 1.0, "{end:?} instead of {expected:?}");
}

#[test]
fn a_clip_can_be_stepped_through_played_and_deleted_while_it_is_open() {
    let folder = Folder::new("clip-review");
    let (path, recorded) = save_test_clip(&folder);
    let recorded = frames(&recorded);
    let (source, segments) = open(&path).unwrap();
    let view = Arc::new(BufferView::of_clip(|| {}, "test".to_owned(), source, segments));
    let review = Review::start(&view, || {}).unwrap();
    review.send(Command::SetVisible(true));

    let shows = |position: usize| {
        let entry = recorded[position];
        let screen = wait_for(&review, &format!("frame {position}"), |screen| {
            screen.picture.as_ref().is_some_and(|picture| picture.at == entry.at)
        });
        let picture = screen.picture.unwrap();
        assert_eq!(picture.number, entry.number);
        let middle = picture.rgba.len() / 2 + picture.size.width as usize * 2;
        let brightness = f64::from(picture.rgba[middle]) * 219.0 / 255.0 + 16.0;
        let expected = f64::from((position as u32 % 256).clamp(16, 235));
        assert!((brightness - expected).abs() <= 2.0, "frame {position}: {brightness}");
    };
    review.send(Command::Show { time: recorded[250].at, exact: true });
    shows(250);
    for position in (241..250).rev().filter(|position| position % 4 != 3) {
        review.send(Command::Step { forward: false, pressed: Instant::now() });
        shows(position);
    }

    review.send(Command::Show { time: recorded[280].at, exact: true });
    shows(280);
    review.send(Command::Play { speed: 1.0 });
    wait_for(&review, "the end", |screen| {
        screen.playback == Playback::Paused
            && screen.picture.as_ref().is_some_and(|picture| picture.at == recorded[298].at)
    });

    let end = Instant::now() + Duration::from_secs(5);
    while fs::remove_file(&path).is_err() {
        assert!(Instant::now() < end, "the clip stays open");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_list_follows_the_folder() {
    let folder = Folder::new("clip-list");
    let (path, recorded) = save_test_clip(&folder);
    let clips = path.parent().unwrap();
    let copy = clips.join("Renamed copy.MP4");
    fs::copy(&path, &copy).unwrap();
    fs::write(clips.join("broken.mp4"), "not a video").unwrap();
    fs::write(clips.join("Old game 2026-12-21 10.26.50.mp4"), "not a video").unwrap();
    fs::write(clips.join("unfinished.mp4.part"), "").unwrap();
    fs::write(clips.join("notes.txt"), "").unwrap();

    let found = scan(clips, &[]).unwrap();
    assert_eq!(found.len(), 4);
    let named = |name: &str| found.iter().find(|clip| clip.name == name);
    assert_eq!(named("broken").unwrap().length, None);
    assert_eq!(named("broken").unwrap().title, None);
    let old = named("Old game 2026-12-21 10.26.50").unwrap();
    assert_eq!(old.title.as_deref(), Some("Old game"));
    assert_eq!(named("Renamed copy").unwrap().title.as_deref(), Some(TITLE));
    let length = named("Renamed copy").unwrap().length.unwrap();
    let expected = recorded[recorded.len() - 1].index.end - recorded[0].index.start;
    assert!((length - expected).as_millis_f64().abs() < 50.0, "{length:?}, not {expected:?}");

    fs::remove_file(&copy).unwrap();
    let left = scan(clips, &found).unwrap();
    assert_eq!(left.len(), 3);
    assert!(scan(&clips.join("missing"), &[]).unwrap().is_empty());
}
