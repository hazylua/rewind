//! Plays the buffer's sound along with its pictures.

use std::io;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use rewind_core::audio_map::{SAMPLE_RATE, sample_at};
use rewind_core::time::Ticks;
use wasapi::{
    AudioClient, AudioClock, AudioRenderClient, Direction, Handle, StreamMode, WasapiError,
    initialize_mta,
};

use super::reader::SoundReader;
use super::{SAMPLE_BYTES, wave_format};
use crate::buffer::BufferView;
use crate::encode::CHANNELS;

/// How much sound is handed to Windows ahead of time, in units of 100 ns. Enough to
/// decode in, and not so much that a pause is late.
const AHEAD: i64 = 500_000;
/// Sound that is further off the pictures than this jumps to where they are.
const TOLERANCE: i64 = SAMPLE_RATE / 50;
const WAIT_MILLIS: u32 = 100;

/// Says which moment is on screen at any time: `from` was at `started`, and it goes
/// on from there at normal speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cue {
    pub from: Ticks,
    pub started: Instant,
}

/// The thread ends when this is dropped.
pub struct Speaker {
    cues: Sender<Option<Cue>>,
    last: Option<Cue>,
}

impl Speaker {
    pub fn start(view: Arc<BufferView>) -> io::Result<Self> {
        let (cues, received) = unbounded();
        let play = move || {
            if let Err(error) = initialize_mta().ok() {
                tracing::error!(%error, "can't play sound");
                return;
            }
            while let Ok(cue) = received.recv() {
                if let Some(cue) = cue
                    && let Err(error) = play(&view, cue, &received)
                {
                    tracing::warn!(%error, "can't play sound");
                }
            }
        };
        thread::Builder::new().name("speaker".to_owned()).spawn(play)?;
        Ok(Self { cues, last: None })
    }

    /// `None` is silence.
    pub fn follow(&mut self, cue: Option<Cue>) {
        if cue != self.last {
            self.last = cue;
            if self.cues.send(cue).is_err() {
                tracing::debug!("the speaker thread has ended");
            }
        }
    }
}

/// Plays until there is nothing to play any more.
fn play(
    view: &Arc<BufferView>,
    mut cue: Cue,
    cues: &Receiver<Option<Cue>>,
) -> Result<(), WasapiError> {
    let Some(mut reader) = SoundReader::new(view) else { return Ok(()) };
    let mut output = Output::open()?;
    let mut next = None;
    tracing::debug!(from = cue.from.0, late = since(cue.started).0, "playing sound");
    loop {
        // Only the newest counts.
        match cues.try_iter().last() {
            Some(Some(newer)) => cue = newer,
            Some(None) => return output.client.stop_stream(),
            None => {}
        }
        let Some(delay) = output.delay()? else {
            let _signalled = output.event.wait_for_event(WAIT_MILLIS);
            continue;
        };
        let room = output.client.get_available_space_in_frames()?;
        let on_screen = sample_at(cue.from + since(cue.started) + delay);
        let at = next.filter(|next: &i64| (next - on_screen).abs() <= TOLERANCE);
        let at = at.unwrap_or(on_screen);
        let samples = reader.read(&view.segments(), at, room as usize);
        let bytes: Vec<u8> = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        debug_assert_eq!(bytes.len(), room as usize * CHANNELS * SAMPLE_BYTES);
        output.write(&bytes)?;
        next = Some(at + i64::from(room));
        // If it doesn't come, the next round finds out why.
        let _signalled = output.event.wait_for_event(WAIT_MILLIS);
        if cues.is_empty() && Arc::strong_count(view) == 1 {
            return output.client.stop_stream();
        }
    }
}

struct Output {
    client: AudioClient,
    renderer: AudioRenderClient,
    event: Handle,
    clock: AudioClock,
    /// What the clock counts per second.
    frequency: f64,
    /// Samples handed over so far.
    written: u64,
}

impl Output {
    fn open() -> Result<Self, WasapiError> {
        // Moves to another device along with everything else.
        let mut client = AudioClient::new_default_device_client(Direction::Render)?;
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: AHEAD };
        client.initialize_client(&wave_format(), Direction::Render, mode, None)?;
        let (event, renderer) = (client.set_get_eventhandle()?, client.get_audiorenderclient()?);
        let clock = client.get_audioclock()?;
        let frequency = clock.get_frequency()? as f64;
        let mut output = Self { client, renderer, event, clock, frequency, written: 0 };
        // Decoding the first sound takes a moment, in which nothing may run out.
        let room = output.client.get_available_space_in_frames()? as usize;
        output.write(&vec![0; room * CHANNELS * SAMPLE_BYTES])?;
        output.client.start_stream()?;
        Ok(output)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), WasapiError> {
        self.written += (bytes.len() / (CHANNELS * SAMPLE_BYTES)) as u64;
        self.renderer.write_to_device(bytes, None)
    }

    /// How long until what is written now is heard. `None` until the device has
    /// started, which takes a moment that nobody knows ahead of time.
    fn delay(&self) -> Result<Option<Ticks>, WasapiError> {
        // Counts what has left the speakers, not what Windows has taken.
        let (played, _) = self.clock.get_position()?;
        if played == 0 {
            return Ok(None);
        }
        let left = self.written as f64 / SAMPLE_RATE as f64 - played as f64 / self.frequency;
        Ok(Some(Ticks((left * Ticks::PER_SECOND as f64) as i64)))
    }
}

fn since(start: Instant) -> Ticks {
    let elapsed: Duration = start.elapsed();
    Ticks((elapsed.as_nanos() / 100) as i64)
}
