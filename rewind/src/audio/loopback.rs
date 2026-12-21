//! Records the sound of one program.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use rewind_core::time::Ticks;
use wasapi::{AudioClient, DeviceEnumerator, Direction, StreamMode, WasapiError, initialize_mta};

use super::{SAMPLE_BYTES, wave_format};
use crate::encode::CHANNELS;

/// Windows dates a program's own sound later than it's heard, by 13 to 22 ms
/// depending on the moment the recording starts. Measured on Windows 10 build 19045
/// against the times the speakers' device reports for the same sound.
const PROGRAM_LAG: Ticks = Ticks::from_millis(17);
/// Room for a moment in which Windows doesn't run this thread, in units of 100 ns.
const DEVICE_BUFFER: i64 = 2_000_000;
/// Blocks are 10 ms, so this is enough for the encoder to be busy for 5 seconds.
const BLOCKS: usize = 500;
/// How often to look whether to stop when no sound comes.
const CHECK_MILLIS: u32 = 100;
/// How long to wait after an error, like a device that was unplugged.
const RETRY: Duration = Duration::from_secs(1);

/// Sound that was heard from `at` on. The channels alternate.
pub struct Block {
    pub at: Ticks,
    pub samples: Vec<f32>,
}

/// Whose sound is recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Program,
    /// Older versions of Windows can't tell the programs apart.
    Everything,
}

/// Records until it's dropped.
pub struct Loopback {
    stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Loopback {
    /// `report` is told whose sound it is once that is known, or why there is none.
    pub fn start(
        process: u32,
        report: impl Fn(Result<Heard, String>) + Send + 'static,
    ) -> std::io::Result<(Self, Receiver<Block>)> {
        let (blocks, receiver) = bounded(BLOCKS);
        let stopped = Arc::new(AtomicBool::new(false));
        let listener = Listener { process, blocks, stopped: Arc::clone(&stopped) };
        let listen = move || listener.run(&report);
        let thread = thread::Builder::new().name("sound".to_owned()).spawn(listen)?;
        Ok((Self { stopped, thread: Some(thread) }, receiver))
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if self.thread.take().is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("the sound thread crashed");
        }
    }
}

struct Listener {
    process: u32,
    blocks: Sender<Block>,
    stopped: Arc<AtomicBool>,
}

impl Listener {
    fn run(&self, report: &impl Fn(Result<Heard, String>)) {
        if let Err(error) = initialize_mta().ok() {
            report(Err(error.to_string()));
            return;
        }
        let mut reported = None;
        // After that, an error must not lead to recording other programs.
        let mut only_program = false;
        while !self.stopped.load(Ordering::Relaxed) {
            let opened = if only_program {
                open_program(self.process).map(|client| (client, Heard::Program))
            } else {
                open(self.process)
            };
            let result = opened.and_then(|(client, heard)| {
                only_program = heard == Heard::Program;
                let state = Ok(heard);
                if reported.as_ref() != Some(&state) {
                    tracing::info!(?heard, "recording sound");
                    report(state.clone());
                    reported = Some(state);
                }
                self.listen(&client, heard)
            });
            if let Err(error) = result {
                let state = Err(error.to_string());
                if reported.as_ref() != Some(&state) {
                    tracing::warn!(%error, "can't record sound, trying again");
                    report(state.clone());
                    reported = Some(state);
                }
                thread::sleep(RETRY);
            }
        }
    }

    fn listen(&self, client: &AudioClient, heard: Heard) -> Result<(), WasapiError> {
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        let lag = if heard == Heard::Program { PROGRAM_LAG } else { Ticks(0) };
        client.start_stream()?;
        let mut is_behind = false;
        while !self.stopped.load(Ordering::Relaxed) {
            // Without any sound playing there may be no events, which isn't an error.
            let _signalled = event.wait_for_event(CHECK_MILLIS);
            while let Some(frames) = capture.get_next_packet_size()?.filter(|frames| *frames > 0) {
                let mut bytes = vec![0; frames as usize * CHANNELS * SAMPLE_BYTES];
                let (_, info) = capture.read_from_device(&mut bytes)?;
                if info.flags.timestamp_error {
                    tracing::debug!("sound without a time");
                    continue;
                }
                let samples = bytes.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes));
                let at = Ticks(info.timestamp as i64) - lag;
                match self.blocks.try_send(Block { at, samples: samples.collect() }) {
                    Ok(()) => is_behind = false,
                    Err(TrySendError::Disconnected(_)) => return Ok(()),
                    Err(TrySendError::Full(_)) => {
                        // The encoder fills the gap with silence.
                        if !std::mem::replace(&mut is_behind, true) {
                            tracing::warn!("lost sound: the encoder is behind");
                        }
                    }
                }
            }
        }
        client.stop_stream()
    }
}

fn open(process: u32) -> Result<(AudioClient, Heard), WasapiError> {
    match open_program(process) {
        Ok(client) => Ok((client, Heard::Program)),
        Err(error) => {
            tracing::warn!(%error, "can't record the program's own sound");
            let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
            Ok((initialized(device.get_iaudioclient()?)?, Heard::Everything))
        }
    }
}

fn open_program(process: u32) -> Result<AudioClient, WasapiError> {
    initialized(AudioClient::new_application_loopback_client(process, true)?)
}

fn initialized(mut client: AudioClient) -> Result<AudioClient, WasapiError> {
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: DEVICE_BUFFER };
    client.initialize_client(&wave_format(), Direction::Capture, mode, None)?;
    Ok(client)
}
