use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError, bounded};
use rewind_core::placement::Size;
use rewind_core::settings::FrameRateCap;
use rewind_core::time::Ticks;
use rewind_core::timing::FrameRateLimiter;

use crate::ffi::d3d::{
    ComputeQueue, Error, Gpu, Texture, create_bgra_texture, create_texture_like,
};

const TEXTURES: usize = 9;
const MOST_TEXTURES: usize = 27;

#[derive(Debug, Default)]
pub struct CaptureCounters {
    pub delivered: AtomicU64,
    pub capped: AtomicU64,
    pub lost: AtomicU64,
}

pub struct CapturedFrame {
    pub(crate) texture: Texture,
    pub captured_at: Ticks,
}

pub enum Received {
    Frame(CapturedFrame),
    Nothing,
    Ended,
}

pub struct FrameWriter {
    gpu: Gpu,
    queue: ComputeQueue,
    limiter: FrameRateLimiter,
    free: Receiver<Texture>,
    filled: Sender<CapturedFrame>,
    recycle: Sender<Texture>,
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
                create_texture_like(&self.gpu, source)?
            }
            Err(_) => {
                self.count_lost(captured_at);
                return Ok(());
            }
        };
        if !texture.is_like(source) {
            texture = create_texture_like(&self.gpu, source)?;
        }
        self.queue.copy(source, &texture)?;
        match self.filled.try_send(CapturedFrame { texture, captured_at }) {
            Ok(()) => {}
            Err(TrySendError::Full(frame)) => {
                self.count_lost(captured_at);
                give_back(&self.recycle, frame.texture);
            }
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
    pub fn next(&self) -> Option<CapturedFrame> {
        self.filled.recv().ok()
    }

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

fn give_back(recycle: &Sender<Texture>, texture: Texture) {
    let _shutting_down = recycle.try_send(texture);
}
