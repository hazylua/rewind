//! Plays a click at the moment every 60th frame is on the monitor.

use std::f32::consts::TAU;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rewind_core::frame_pattern::{CLICK_FRAMES, CLICK_HERTZ, CLICK_SECONDS};
use wasapi::{
    AudioClient, Direction, SampleType, StreamMode, WasapiError, WaveFormat, initialize_mta,
};

const RATE: usize = 48_000;
/// Loud enough for a recording, but hardly for ears.
const VOLUME: f32 = 0.002;

/// How long after a frame is due it's on the monitor: 16 to 26 ms at 144 Hz, compared
/// with the times Windows gives captured frames.
const SHOWN_AFTER: Duration = Duration::from_millis(20);

/// `drawn` is the number of the last frame and when it was due.
pub fn play(drawn: &Mutex<(u32, Instant)>) -> Result<(), WasapiError> {
    initialize_mta().ok()?;
    let mut client = AudioClient::new_default_device_client(Direction::Render)?;
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 200_000 };
    client.initialize_client(&format, Direction::Render, mode, None)?;
    let event = client.set_get_eventhandle()?;
    let (renderer, clock) = (client.get_audiorenderclient()?, client.get_audioclock()?);
    let frequency = clock.get_frequency()? as f64;
    client.start_stream()?;

    let mut written = 0u64;
    loop {
        let room = client.get_available_space_in_frames()?;
        let (played, _) = clock.get_position()?;
        // What is written now is heard once everything before it has been played.
        let queued = written as f64 / RATE as f64 - played as f64 / frequency;
        let heard = Instant::now() + Duration::from_secs_f64(queued.max(0.0));
        let (number, due) = *drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut bytes = Vec::with_capacity(room as usize * 8);
        for sample in 0..room {
            let at = heard + Duration::from_secs_f64(f64::from(sample) / RATE as f64);
            let frames = f64::from(number) + seconds_between(due + SHOWN_AFTER, at) * 60.0;
            let since_click = frames.rem_euclid(f64::from(CLICK_FRAMES)) / 60.0;
            let level = click(since_click as f32).to_le_bytes();
            bytes.extend([level, level].concat());
        }
        renderer.write_to_device(&bytes, None)?;
        written += u64::from(room);
        // Nothing is wrong if it doesn't come: the next round writes more.
        let _signalled = event.wait_for_event(100);
    }
}

fn click(since: f32) -> f32 {
    if since < CLICK_SECONDS { VOLUME * (since * CLICK_HERTZ * TAU).sin() } else { 0.0 }
}

fn seconds_between(from: Instant, to: Instant) -> f64 {
    match to.checked_duration_since(from) {
        Some(later) => later.as_secs_f64(),
        None => -(from - to).as_secs_f64(),
    }
}
