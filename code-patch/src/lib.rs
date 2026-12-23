#![allow(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

mod copy;
mod decode;
mod image;
mod near;
mod patch;
mod threads;

pub use image::Image;
pub use patch::{Patch, Start, replace_start};
pub use threads::run_while_none_is_at;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotInFile,
    OtherFile,
    UnknownCode,
    TooFar,
    Misplaced,
    Busy,
    Changed,
    Windows(windows::core::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error)
    }
}
