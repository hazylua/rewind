mod account;
mod sign_in;
mod transfer;

use std::io;
use std::path::Path;
use std::time::Duration;

use rewind_core::youtube::{Refusal, TitleProblem, title_problem};

use crate::ffi::http::{self, Answer};
use crate::ffi::shell;
use crate::messages::message;
use crate::upload::{self, Destination, GoOn, Upload, Visibility};
use account::Account;

const CLIENT_ID: Option<&str> = option_env!("REWIND_YOUTUBE_CLIENT_ID");
const CLIENT_SECRET: Option<&str> = option_env!("REWIND_YOUTUBE_CLIENT_SECRET");
const TOKEN_FILE: &str = "youtube-token";

pub struct Youtube {
    account: Account,
    videos: String,
    first_pause: Duration,
}

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("stopped")]
    Stopped,
    #[error(transparent)]
    Http(http::Error),
    #[error(transparent)]
    Windows(#[from] windows::core::Error),
    #[error("{}", message!("youtube.cantListen", error = .0))]
    CantListen(io::Error),
    #[error("{}", message!("youtube.notAllowed", error = .0))]
    NotAllowed(String),
    #[error("{}", describe(.status, .refusal))]
    Refused { status: u32, refusal: Option<Refusal> },
    #[error("{}", message!("youtube.unknownAnswer"))]
    UnknownAnswer,
    #[error("{}", message!("youtube.cantReadClip", error = .0))]
    CantReadClip(io::Error),
}

impl Youtube {
    pub fn of_this_build(data_folder: &Path) -> Option<Self> {
        let id = CLIENT_ID.filter(|id| !id.is_empty())?;
        let secret = CLIENT_SECRET.filter(|secret| !secret.is_empty());
        Some(Self {
            account: Account::new(id, secret, data_folder.join(TOKEN_FILE), shell::open_page),
            videos: "https://www.googleapis.com/upload/youtube/v3/videos".to_owned(),
            first_pause: Duration::from_secs(1),
        })
    }
}

impl Destination for Youtube {
    fn name(&self) -> &'static str {
        "YouTube"
    }

    fn visibilities(&self) -> &'static [Visibility] {
        &[Visibility::Private, Visibility::Unlisted, Visibility::Public]
    }

    fn title_problem(&self, title: &str) -> Option<String> {
        title_problem(title).map(|problem| match problem {
            TitleProblem::Empty => message!("youtube.titleEmpty").to_owned(),
            TitleProblem::TooLong { longest } => message!("youtube.titleTooLong", max = longest),
            TitleProblem::AngleBrackets => message!("youtube.titleAngleBrackets").to_owned(),
        })
    }

    fn is_signed_in(&self) -> bool {
        self.account.is_signed_in()
    }

    fn sign_out(&self) -> io::Result<()> {
        self.account.sign_out()
    }

    fn upload(&self, upload: &Upload, go_on: GoOn) -> Result<String, upload::Error> {
        Ok(format!("https://youtu.be/{}", self.send(upload, go_on)?))
    }
}

impl From<http::Error> for Error {
    fn from(error: http::Error) -> Self {
        match error {
            http::Error::Stopped => Self::Stopped,
            error => Self::Http(error),
        }
    }
}

impl From<Error> for upload::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Stopped => Self::Stopped,
            error => Self::Failed(Box::new(error)),
        }
    }
}

impl Error {
    fn refused(answer: &Answer) -> Self {
        Self::Refused { status: answer.status, refusal: Refusal::from_answer(&answer.body) }
    }
}

fn describe(status: &u32, refusal: &Option<Refusal>) -> String {
    match refusal {
        Some(Refusal::NoChannel) => message!("youtube.noChannel").to_owned(),
        Some(Refusal::AppLimit) => message!("youtube.appLimit").to_owned(),
        Some(Refusal::ChannelLimit) => message!("youtube.channelLimit").to_owned(),
        Some(Refusal::Other(text)) => message!("youtube.refused", status = status, text = text),
        Some(Refusal::SignInExpired) | None => format!("HTTP {status}"),
    }
}

#[cfg(test)]
mod tests;
