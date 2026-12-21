use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{fs, thread};

use crossbeam_channel::{Receiver, unbounded};
use rewind_core::ring::Segment;

use super::*;
use crate::buffer::test_segments::{encode_video, write_segments};
use crate::buffer::{BufferFolder, BufferView, Files, Message, Source, StreamFormats};
use crate::encode::AudioEncoder;

/// Three segments with a frame every 1/60 s. Frame `n` is a plain grey of
/// brightness `n`, starting over at 256.
struct Recorded {
    path: PathBuf,
    view: Arc<BufferView>,
    requests: Receiver<Message>,
    segments: Vec<Arc<Segment>>,
}

impl Recorded {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rewind-{name}-{}", std::process::id()));
        let folder = Arc::new(BufferFolder::open(&path).unwrap());
        let (video, packets) = encode_video();
        let mut audio = AudioEncoder::new().unwrap();
        let formats = StreamFormats {
            video: ffmpeg_next::codec::Parameters::from(&video),
            audio: audio.parameters(),
        };
        let segments = write_segments(&path, &video, &mut audio, packets);
        let view = Arc::new(BufferView::new(|| {}));
        let (sender, requests) = unbounded();
        view.start("test".to_owned(), Source { files: Files::Buffer(folder), formats }, sender);
        let segments: Vec<_> = segments.into_iter().map(Arc::new).collect();
        for segment in &segments {
            view.add_segment(Arc::clone(segment));
        }
        Self { path, view, requests, segments }
    }

    fn time_of(&self, number: u64) -> Ticks {
        let mut frames = self.segments.iter().flat_map(|segment| &segment.index.frames);
        frames.find(|frame| frame.number == number).unwrap().at
    }
}

impl Drop for Recorded {
    fn drop(&mut self) {
        // The readers may need a moment to close their files.
        for _ in 0..50 {
            if fs::remove_dir_all(&self.path).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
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

/// The brightness the encoder was given, read back from the picture.
fn brightness(picture: &Picture) -> i32 {
    let middle = picture.rgba.len() / 2 + picture.size.width as usize * 2;
    (f64::from(picture.rgba[middle]) * 219.0 / 255.0 + 16.0).round() as i32
}

#[test]
fn shows_exactly_the_frame_at_a_moment() {
    let recorded = Recorded::new("exact");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    // Forwards within a group, backwards, into other segments, the last frame.
    for number in [40, 45, 41, 200, 119, 120, 121, 60, 299, 29] {
        let time = recorded.time_of(number) + Ticks(1000);
        review.send(Command::Show { time, exact: true });
        let screen = wait_for(&review, &format!("frame {number}"), |screen| {
            screen.position == time
                && screen.picture.as_ref().is_some_and(|picture| picture.number == number)
        });
        assert_eq!(screen.playback, Playback::Paused);
        let picture = screen.picture.unwrap();
        assert_eq!(picture.at, recorded.time_of(number));
        let expected = (number % 256) as i32;
        let found = brightness(&picture);
        // Video doesn't use the values below 16 and above 235.
        let expected = expected.clamp(16, 235);
        assert!((found - expected).abs() <= 2, "frame {number}: {found} instead of {expected}");
    }
}

#[test]
fn dragging_shows_keyframes() {
    let recorded = Recorded::new("drag");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    review.send(Command::Show { time: recorded.time_of(100), exact: false });
    let screen = wait_for(&review, "a picture", |screen| screen.picture.is_some());
    assert_eq!(screen.picture.unwrap().number, 90);
}

#[test]
fn plays_across_segments_at_the_right_speed_and_then_waits_for_more() {
    let recorded = Recorded::new("play");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    let from = recorded.time_of(210);
    review.send(Command::Show { time: from, exact: true });
    wait_for(&review, "the start", |screen| screen.picture.is_some());
    review.send(Command::Play { speed: 1.0 });
    let started = Instant::now();
    let screen = wait_for(&review, "the last frame", |screen| {
        screen.picture.as_ref().is_some_and(|picture| picture.number == 299)
    });
    let expected = (recorded.time_of(299) - from).as_millis_f64();
    let took = started.elapsed().as_secs_f64() * 1000.0;
    assert!((took - expected).abs() < 400.0, "{took} ms instead of {expected} ms");
    drop(screen);
    wait_for(&review, "live", |screen| screen.playback == Playback::Live);
}

#[test]
fn plays_backwards_to_the_start_and_stops() {
    let recorded = Recorded::new("back");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    review.send(Command::Show { time: recorded.time_of(130), exact: true });
    wait_for(&review, "the start", |screen| screen.picture.is_some());
    review.send(Command::Play { speed: -4.0 });
    let screen = wait_for(&review, "the first frame", |screen| {
        screen.playback == Playback::Paused
            && screen.picture.as_ref().is_some_and(|picture| picture.number == 0)
    });
    assert_eq!(screen.position, recorded.time_of(0));
}

#[test]
fn makes_a_thumbnail_for_every_segment_and_forgets_deleted_ones() {
    let recorded = Recorded::new("thumbnails");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.thumbnails.update();
    let end = Instant::now() + Duration::from_secs(10);
    while recorded.segments.iter().any(|segment| review.thumbnails.get(segment.id).is_none()) {
        assert!(Instant::now() < end, "thumbnails are missing");
        thread::sleep(Duration::from_millis(5));
    }
    let picture = review.thumbnails.get(0).unwrap();
    assert_eq!((picture.size.width, picture.size.height), (107, 80));
    recorded.view.remove_segments(&[0]);
    review.thumbnails.update();
    while review.thumbnails.get(0).is_some() {
        assert!(Instant::now() < end, "a deleted segment still has a thumbnail");
        thread::sleep(Duration::from_millis(5));
    }
}

fn step_to(review: &Review, number: u64, forward: bool) -> Arc<Picture> {
    review.send(Command::Step { forward, pressed: Instant::now() });
    let screen = wait_for(review, &format!("a step to {number}"), |screen| {
        screen.picture.as_ref().is_some_and(|picture| picture.number == number)
    });
    assert_eq!(screen.playback, Playback::Paused);
    screen.picture.unwrap()
}

#[test]
fn steps_show_every_frame_in_both_directions() {
    let recorded = Recorded::new("steps");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    review.send(Command::Show { time: recorded.time_of(20), exact: true });
    wait_for(&review, "the start", |screen| screen.picture.is_some());
    // Over the ends of groups and of the first segment.
    for (numbers, forward) in
        [((21..=130).collect::<Vec<_>>(), true), ((15..130).rev().collect(), false)]
    {
        for number in numbers {
            let picture = step_to(&review, number, forward);
            assert_eq!(picture.at, recorded.time_of(number));
            let expected = (number as i32).clamp(16, 235);
            let found = brightness(&picture);
            assert!((found - expected).abs() <= 2, "frame {number}: {found}");
        }
    }
    let gap = review.screen().since_previous;
    assert_eq!(gap, Some(recorded.time_of(15) - recorded.time_of(14)));
}

#[test]
fn steps_count_even_when_they_come_faster_than_pictures() {
    let recorded = Recorded::new("burst");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    review.send(Command::Show { time: recorded.time_of(100), exact: true });
    for forward in [false; 40].into_iter().chain([true; 5]) {
        review.send(Command::Step { forward, pressed: Instant::now() });
    }
    let at = recorded.time_of(65);
    wait_for(&review, "35 steps back", |screen| {
        screen.position == at && screen.picture.as_ref().is_some_and(|picture| picture.at == at)
    });
}

#[test]
fn stepping_stops_at_the_ends_of_the_buffer() {
    let recorded = Recorded::new("ends");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    for (number, forward, back) in [(0, false, 1), (299, true, 298)] {
        review.send(Command::Show { time: recorded.time_of(number), exact: true });
        // The first step goes nowhere, so the second one leaves the end.
        review.send(Command::Step { forward, pressed: Instant::now() });
        step_to(&review, back, !forward);
    }
}

#[test]
fn slow_reverse_shows_more_than_keyframes() {
    let recorded = Recorded::new("reverse");
    let review = Review::start(&recorded.view, || {}).unwrap();
    review.send(Command::SetVisible(true));
    review.send(Command::Show { time: recorded.time_of(150), exact: true });
    wait_for(&review, "the start", |screen| screen.picture.is_some());
    review.send(Command::Play { speed: -1.0 });
    let numbers = Mutex::new(vec![150]);
    wait_for(&review, "a second of reverse", |screen| {
        let number = screen.picture.as_ref().unwrap().number;
        let mut numbers = numbers.lock().unwrap();
        if numbers.last() != Some(&number) {
            numbers.push(number);
        }
        number <= 90
    });
    let numbers = numbers.into_inner().unwrap();
    assert!(numbers.is_sorted_by(|before, after| before > after), "{numbers:?}");
    // Most of the 60 frames, even on a busy computer.
    assert!(numbers.len() > 30, "{numbers:?}");
}

#[test]
fn keeps_the_selection_instead_of_the_playhead_until_it_is_hidden() {
    let recorded = Recorded::new("keep");
    let review = Review::start(&recorded.view, || {}).unwrap();
    let next = || match recorded.requests.recv_timeout(Duration::from_secs(10)).unwrap() {
        Message::Hold(range) => range,
        _ => panic!("the review thread only holds segments"),
    };
    review.send(Command::SetVisible(true));
    let around = Ticks::from_seconds(30);
    assert_eq!(next(), Some((Ticks(0) - around, around)));
    let (start, end) = (Ticks::from_seconds(1), Ticks::from_seconds(2));
    review.send(Command::Keep(Some(Span { start, end })));
    assert_eq!(next(), Some((start, end)));
    // The playhead doesn't matter now.
    review.send(Command::Show { time: recorded.time_of(299), exact: true });
    review.send(Command::Keep(None));
    let at = recorded.time_of(299);
    assert_eq!(next(), Some((at - around, at + around)));
    review.send(Command::Keep(Some(Span { start, end })));
    assert_eq!(next(), Some((start, end)));
    review.send(Command::SetVisible(false));
    assert_eq!(next(), None);
}
