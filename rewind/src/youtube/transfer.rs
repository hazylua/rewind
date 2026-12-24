use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::thread;
use std::time::{Duration, Instant};

use rewind_core::youtube::{received, video, video_id};

use super::{Error, Youtube};
use crate::ffi::http::{self, Answer, Request};
use crate::upload::{GoOn, Stage, Upload, Visibility};

pub(super) const CHUNK: u64 = 32 * 256 * 1024;
const VIDEO: &str = "video/mp4";
const MOST_FAILURES: u32 = 8;
const LONGEST_PAUSE: Duration = Duration::from_secs(32);
const LOOK: Duration = Duration::from_millis(100);

enum Sent {
    Part(u64),
    Everything { id: String },
}

struct Clip {
    file: File,
    bytes: u64,
}

impl Youtube {
    pub(super) fn send(&self, upload: &Upload, go_on: GoOn) -> Result<String, Error> {
        let mut clip = Clip::open(upload).map_err(Error::CantReadClip)?;
        let session = match self.start_session(upload, clip.bytes, go_on) {
            Err(Error::Refused { status: 401, .. }) => {
                self.account.forget_access();
                self.start_session(upload, clip.bytes, go_on)?
            }
            session => session?,
        };
        let (mut arrived, mut failures, mut is_known) = (0, 0, true);
        loop {
            let result = if is_known {
                self.send_part(&session, &mut clip, arrived, go_on)
            } else {
                self.ask_what_arrived(&session, &clip, arrived, go_on)
            };
            let error = match result {
                Ok(Sent::Everything { id }) => return Ok(id),
                Ok(Sent::Part(now)) => {
                    let has_moved = now > arrived;
                    let is_stuck = now >= clip.bytes || is_known && !has_moved;
                    (arrived, is_known) = (now, true);
                    if !is_stuck {
                        failures = if has_moved { 0 } else { failures };
                        continue;
                    }
                    Error::UnknownAnswer
                }
                Err(error) => error,
            };
            if failures == MOST_FAILURES || !self.may_pass(&error) {
                return Err(error);
            }
            tracing::warn!(%error, arrived, "an upload was interrupted");
            pause((self.first_pause * 2_u32.pow(failures)).min(LONGEST_PAUSE), || {
                go_on(Stage::Sending(clip.fraction(arrived)))
            })?;
            failures += 1;
            is_known = false;
        }
    }

    fn start_session(&self, upload: &Upload, bytes: u64, go_on: GoOn) -> Result<String, Error> {
        let token = self.account.access_token(go_on)?;
        let url = format!("{}?uploadType=resumable&part=snippet,status", self.videos);
        let request = Request {
            method: "POST",
            url: &url,
            headers: &[
                ("Authorization", &format!("Bearer {token}")),
                ("Content-Type", "application/json; charset=UTF-8"),
                ("X-Upload-Content-Length", &bytes.to_string()),
                ("X-Upload-Content-Type", VIDEO),
            ],
            body: &video(&upload.title, privacy(upload.visibility)),
        };
        let answer = http::send(&request, |_| go_on(Stage::Sending(0.0)))?;
        match answer.status {
            200 => answer.location.ok_or(Error::UnknownAnswer),
            _ => Err(Error::refused(&answer)),
        }
    }

    fn send_part(
        &self,
        session: &str,
        clip: &mut Clip,
        from: u64,
        go_on: GoOn,
    ) -> Result<Sent, Error> {
        let part = clip.part(from).map_err(Error::CantReadClip)?;
        let total = clip.bytes;
        let range = format!("bytes {from}-{}/{total}", from + part.len() as u64 - 1);
        self.put(session, &range, &part, go_on, |sent| clip.fraction(from + sent))
    }

    fn ask_what_arrived(
        &self,
        session: &str,
        clip: &Clip,
        arrived: u64,
        go_on: GoOn,
    ) -> Result<Sent, Error> {
        let range = format!("bytes */{}", clip.bytes);
        self.put(session, &range, &[], go_on, |_| clip.fraction(arrived))
    }

    fn put(
        &self,
        session: &str,
        range: &str,
        body: &[u8],
        go_on: GoOn,
        fraction: impl Fn(u64) -> f32,
    ) -> Result<Sent, Error> {
        let token = self.account.access_token(go_on)?;
        let authorization = format!("Bearer {token}");
        let headers =
            [("Authorization", &*authorization), ("Content-Type", VIDEO), ("Content-Range", range)];
        let request = Request { method: "PUT", url: session, headers: &headers, body };
        let answer = http::send(&request, |sent| go_on(Stage::Sending(fraction(sent as u64))))?;
        read(&answer)
    }

    fn may_pass(&self, error: &Error) -> bool {
        match error {
            Error::Refused { status: 401, .. } => {
                self.account.forget_access();
                true
            }
            Error::Refused { status, .. } => matches!(status, 500 | 502 | 503 | 504),
            Error::Http(http::Error::Windows(_)) | Error::UnknownAnswer => true,
            _ => false,
        }
    }
}

impl Clip {
    fn open(upload: &Upload) -> io::Result<Self> {
        let file = File::open(&upload.clip)?;
        let bytes = file.metadata()?.len();
        if bytes == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Self { file, bytes })
    }

    fn part(&mut self, from: u64) -> io::Result<Vec<u8>> {
        let mut part = vec![0; CHUNK.min(self.bytes.saturating_sub(from)) as usize];
        self.file.seek(SeekFrom::Start(from))?;
        self.file.read_exact(&mut part)?;
        Ok(part)
    }

    fn fraction(&self, sent: u64) -> f32 {
        sent as f32 / self.bytes as f32
    }
}

fn read(answer: &Answer) -> Result<Sent, Error> {
    match answer.status {
        200 | 201 => {
            let id = video_id(&answer.body).ok_or(Error::UnknownAnswer)?;
            Ok(Sent::Everything { id })
        }
        308 => received(answer.range.as_deref()).map(Sent::Part).ok_or(Error::UnknownAnswer),
        _ => Err(Error::refused(answer)),
    }
}

fn privacy(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Private => "private",
        Visibility::Unlisted => "unlisted",
        Visibility::Public => "public",
    }
}

fn pause(length: Duration, go_on: impl Fn() -> bool) -> Result<(), Error> {
    let end = Instant::now() + length;
    while go_on() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        thread::sleep(left.min(LOOK));
    }
    Err(Error::Stopped)
}
