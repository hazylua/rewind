use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::{io, thread};

use crossbeam_channel::{Receiver, Sender, bounded};
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};

use super::Picture;
use super::reader::{PictureMaker, SegmentReader};
use crate::buffer::{BufferView, Source};

const ROOM: Size = Size { width: 240, height: 80 };

type Made = Arc<Mutex<BTreeMap<SegmentId, Option<Arc<Picture>>>>>;

pub struct Thumbnails {
    made: Made,
    wake: Sender<()>,
}

impl Thumbnails {
    pub(super) fn start(
        view: Arc<BufferView>,
        changed: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let made = Made::default();
        let (wake, woken) = bounded(1);
        let maker = Maker {
            view,
            made: Arc::clone(&made),
            pictures: PictureMaker::default(),
            changed: Box::new(changed),
        };
        thread::Builder::new().name("thumbnails".to_owned()).spawn(move || maker.run(&woken))?;
        Ok(Self { made, wake })
    }

    pub fn update(&self) {
        let _already_awake = self.wake.try_send(());
    }

    pub fn get(&self, id: SegmentId) -> Option<Arc<Picture>> {
        self.made.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned().flatten()
    }
}

struct Maker {
    view: Arc<BufferView>,
    made: Made,
    pictures: PictureMaker,
    changed: Box<dyn Fn() + Send>,
}

impl Maker {
    fn run(mut self, woken: &Receiver<()>) {
        while woken.recv().is_ok() {
            let Some(source) = self.view.source() else { continue };
            while let Some(segment) = self.next_missing() {
                let picture = self
                    .make(&source, &segment)
                    .inspect_err(|error| {
                        tracing::debug!(id = segment.id, %error, "can't make a thumbnail");
                    })
                    .ok();
                let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
                made.insert(segment.id, picture.map(Arc::new));
                drop(made);
                (self.changed)();
            }
        }
    }

    fn make(
        &mut self,
        source: &Source,
        segment: &Arc<Segment>,
    ) -> Result<Picture, ffmpeg_next::Error> {
        let mut reader = SegmentReader::new(source.clone(), 1)?;
        reader.go_to(segment, 0)?;
        let first = reader.next()?.ok_or(ffmpeg_next::Error::InvalidData)?;
        self.pictures.make(first, ROOM)
    }

    fn next_missing(&self) -> Option<Arc<Segment>> {
        let segments = self.view.segments();
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.retain(|id, _| segments.binary_search_by_key(id, |segment| segment.id).is_ok());
        segments.iter().rev().find(|segment| !made.contains_key(&segment.id)).cloned()
    }
}
