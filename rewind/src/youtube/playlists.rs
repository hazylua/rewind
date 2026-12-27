use std::time::Duration;

use rewind_core::youtube::{PlaylistPage, form, playlist_entry};

use super::transfer::pause;
use super::{Error, Youtube};
use crate::ffi::http::{self, Request};
use crate::upload::{GoOn, Playlist, Stage};

const MOST_PAGES: usize = 20;
const MOST_FAILURES: u32 = 3;

impl Youtube {
    pub(super) fn list_playlists(&self, go_on: GoOn) -> Result<Vec<Playlist>, Error> {
        let mut playlists = Vec::new();
        let mut from = String::new();
        for _ in 0..MOST_PAGES {
            let mut query = vec![("part", "snippet"), ("mine", "true"), ("maxResults", "50")];
            if !from.is_empty() {
                query.push(("pageToken", &from));
            }
            let answer = self.ask("GET", &format!("playlists?{}", form(&query)), &[], go_on)?;
            let page = PlaylistPage::from_answer(&answer).ok_or(Error::UnknownAnswer)?;
            playlists.extend(
                page.playlists
                    .into_iter()
                    .map(|found| Playlist { id: found.id, title: found.title }),
            );
            match page.next {
                Some(next) => from = next,
                None => break,
            }
        }
        Ok(playlists)
    }

    pub(super) fn add(&self, video: &str, to: &Playlist, go_on: GoOn) -> Result<(), Error> {
        let entry = playlist_entry(&to.id, video);
        let mut failures = 0;
        loop {
            let error = match self.ask("POST", "playlistItems?part=snippet", &entry, go_on) {
                Ok(_) => return Ok(()),
                Err(error) => error,
            };
            let may_pass =
                matches!(error, Error::Refused { status: 409 | 500 | 502 | 503 | 504, .. });
            if failures == MOST_FAILURES || !may_pass {
                return Err(error);
            }
            tracing::warn!(%error, "can't add a video to a playlist yet");
            let length: Duration = self.first_pause * 2_u32.pow(failures);
            pause(length, || go_on(Stage::Sending(1.0)))?;
            failures += 1;
        }
    }

    pub(super) fn ask(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        go_on: GoOn,
    ) -> Result<Vec<u8>, Error> {
        match self.ask_once(method, path, body, go_on) {
            Err(Error::Refused { status: 401, .. }) => {
                self.account.forget_access();
                self.ask_once(method, path, body, go_on)
            }
            answer => answer,
        }
    }

    fn ask_once(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        go_on: GoOn,
    ) -> Result<Vec<u8>, Error> {
        let authorization = self.account.authorization(go_on)?;
        let headers = [
            ("Authorization", &*authorization),
            ("Content-Type", "application/json; charset=UTF-8"),
        ];
        let url = format!("{}/{path}", self.api);
        let request = Request { method, url: &url, headers: &headers, body };
        let answer = http::send(&request, |_| go_on(Stage::Sending(1.0)))?;
        if answer.status == 200 { Ok(answer.body) } else { Err(Error::refused(&answer)) }
    }
}
