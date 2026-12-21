//! The only modules that may use `unsafe`. Everything they export is safe to
//! call: Windows and FFmpeg pointers stay inside.
#![allow(unsafe_code)]

pub mod d3d;
pub mod ffmpeg;
pub mod wgc;
