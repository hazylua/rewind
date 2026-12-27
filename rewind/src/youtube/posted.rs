use rewind_core::youtube::{EntryPage, PostedVideo, form, posted_videos, uploads_playlist};

use super::{Error, Youtube, address};
use crate::upload::{GoOn, Posted};

const MOST_PAGES: usize = 20;

impl Youtube {
    pub(super) fn list_posted(&self, go_on: GoOn) -> Result<Vec<Posted>, Error> {
        let query = form(&[("part", "contentDetails"), ("mine", "true")]);
        let answer = self.ask("GET", &format!("channels?{query}"), &[], go_on)?;
        let Some(uploads) = uploads_playlist(&answer).ok_or(Error::UnknownAnswer)? else {
            return Ok(Vec::new());
        };
        let mut posted = Vec::new();
        let mut from = String::new();
        for _ in 0..MOST_PAGES {
            let page = match self.entries(&uploads, &from, go_on) {
                Err(Error::Refused { status: 404, .. }) => break,
                page => page?,
            };
            if !page.videos.is_empty() {
                posted.extend(self.videos(&page.videos, go_on)?);
            }
            match page.next {
                Some(next) => from = next,
                None => break,
            }
        }
        let unknown = posted.iter().filter(|posted| posted.bytes.is_none()).count();
        tracing::info!(videos = posted.len(), unknown, "listed the channel's videos");
        Ok(posted)
    }

    fn entries(&self, playlist: &str, from: &str, go_on: GoOn) -> Result<EntryPage, Error> {
        let mut query =
            vec![("part", "contentDetails"), ("playlistId", playlist), ("maxResults", "50")];
        if !from.is_empty() {
            query.push(("pageToken", from));
        }
        let answer = self.ask("GET", &format!("playlistItems?{}", form(&query)), &[], go_on)?;
        EntryPage::from_answer(&answer).ok_or(Error::UnknownAnswer)
    }

    fn videos(&self, ids: &[String], go_on: GoOn) -> Result<Vec<Posted>, Error> {
        let query = form(&[("part", "snippet,status,fileDetails"), ("id", &ids.join(","))]);
        let answer = self.ask("GET", &format!("videos?{query}"), &[], go_on)?;
        let videos = posted_videos(&answer).ok_or(Error::UnknownAnswer)?;
        let posted = |PostedVideo { id, title, bytes }| Posted { url: address(&id), title, bytes };
        Ok(videos.into_iter().map(posted).collect())
    }
}
