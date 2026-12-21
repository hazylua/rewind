//! The ring between the capture callback and the encoder: a set of textures that move from the `free` channel to the `filled` one and back.
//! Whoever holds a texture owns it, so neither side can touch one in use.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError, bounded};
use rewind_core::placement::Size;
use rewind_core::settings::FrameRateCap;
use rewind_core::time::Ticks;
use rewind_core::timing::FrameRateLimiter;

use crate::ffi::d3d::{ComputeQueue, Error, Gpu, Texture, create_bgra_texture};

/// Lets the encoder fall about 55 ms behind at 144 Hz, with one more texture for
/// the last picture, which the buffer holds on to.
const TEXTURES: usize = 9;
/// The ring grows up to this when the encoder is held up for longer, which happens
/// rarely. That is about 180 ms at 144 Hz.
const MOST_TEXTURES: usize = 27;

#[derive(Debug, Default)]
pub struct CaptureCounters {
    /// Frames Windows delivered.
    pub delivered: AtomicU64,
    /// Frames the frame-rate cap left out on purpose.
    pub capped: AtomicU64,
    /// Frames dropped because the encoder was too far behind.
    pub lost: AtomicU64,
}

pub struct CapturedFrame {
    pub(crate) texture: Texture,
    pub captured_at: Ticks,
}

/// What `FrameReceiver::wait` found.
pub enum Received {
    Frame(CapturedFrame),
    /// Nothing arrived in time.
    Nothing,
    /// The capture ended and every frame has been received.
    Ended,
}

pub struct FrameWriter {
    gpu: Gpu,
    queue: ComputeQueue,
    limiter: FrameRateLimiter,
    free: Receiver<Texture>,
    filled: Sender<CapturedFrame>,
    recycle: Sender<Texture>,
    /// How many textures there are, here and with the encoder.
    textures: usize,
    counters: Arc<CaptureCounters>,
}

pub struct FrameReceiver {
    filled: Receiver<CapturedFrame>,
    recycle: Sender<Texture>,
}

pub fn create(
    gpu: &Gpu,
    size: Size,
    cap: FrameRateCap,
    counters: Arc<CaptureCounters>,
) -> Result<(FrameWriter, FrameReceiver), Error> {
    let (recycle, free) = bounded(MOST_TEXTURES);
    let (filled_sender, filled) = bounded(MOST_TEXTURES);
    for _ in 0..TEXTURES {
        give_back(&recycle, create_bgra_texture(gpu, size)?);
    }
    let writer = FrameWriter {
        gpu: gpu.clone(),
        queue: ComputeQueue::new(gpu)?,
        limiter: FrameRateLimiter::new(cap),
        free,
        filled: filled_sender,
        recycle: recycle.clone(),
        textures: TEXTURES,
        counters,
    };
    Ok((writer, FrameReceiver { filled, recycle }))
}

impl FrameWriter {
    /// Copies a frame into a free texture and queues it. Never waits for
    /// the encoder: without a free texture the frame is counted as lost.
    pub fn store(&mut self, source: &Texture, captured_at: Ticks) -> Result<(), Error> {
        self.counters.delivered.fetch_add(1, Ordering::Relaxed);
        if !self.limiter.keep(captured_at) {
            self.counters.capped.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let mut texture = match self.free.try_recv() {
            Ok(texture) => texture,
            Err(_) if self.textures < MOST_TEXTURES => {
                self.textures += 1;
                create_bgra_texture(&self.gpu, source.size)?
            }
            Err(_) => {
                self.count_lost(captured_at);
                return Ok(());
            }
        };
        // The window was resized since this texture was made.
        if texture.size != source.size {
            texture = create_bgra_texture(&self.gpu, source.size)?;
        }
        self.queue.copy(source, &texture)?;
        match self.filled.try_send(CapturedFrame { texture, captured_at }) {
            Ok(()) => {}
            Err(TrySendError::Full(frame)) => {
                self.count_lost(captured_at);
                give_back(&self.recycle, frame.texture);
            }
            // The encoder has ended, and reports its own error.
            Err(TrySendError::Disconnected(_)) => {}
        }
        Ok(())
    }

    fn count_lost(&self, captured_at: Ticks) {
        let lost = self.counters.lost.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::warn!(captured_at = captured_at.0, lost, "lost a frame: the encoder is behind");
    }
}

impl FrameReceiver {
    /// Waits for the next frame. `None` means the capture ended and every frame
    /// has been received.
    pub fn next(&self) -> Option<CapturedFrame> {
        self.filled.recv().ok()
    }

    /// Like `next`, but gives up after `timeout`.
    pub fn wait(&self, timeout: Duration) -> Received {
        match self.filled.recv_timeout(timeout) {
            Ok(frame) => Received::Frame(frame),
            Err(RecvTimeoutError::Timeout) => Received::Nothing,
            Err(RecvTimeoutError::Disconnected) => Received::Ended,
        }
    }

    pub fn recycle(&self, frame: CapturedFrame) {
        give_back(&self.recycle, frame.texture);
    }
}

/// Never finds the channel full, since it has room for every texture. While the
/// capture shuts down it can be disconnected, and the texture is dropped.
fn give_back(recycle: &Sender<Texture>, texture: Texture) {
    let _shutting_down = recycle.try_send(texture);
}
