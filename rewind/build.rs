//! Copies the FFmpeg DLLs next to the built programs, where Windows looks for
//! them first.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let ffmpeg = env::var_os("FFMPEG_DIR").map(PathBuf::from).ok_or_else(|| {
        io::Error::other(
            "FFMPEG_DIR isn't set. Run tools/fetch-ffmpeg.ps1 and build from this repository",
        )
    })?;
    println!("cargo:rerun-if-changed={}", ffmpeg.join("PINNED_BUILD").display());

    // OUT_DIR is target/<profile>/build/<package>/out. Test programs run from
    // target/<profile>/deps.
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?);
    let profile = out.ancestors().nth(3).ok_or(io::ErrorKind::NotFound)?;
    for entry in fs::read_dir(ffmpeg.join("bin"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "dll") {
            copy_into(&path, profile)?;
            copy_into(&path, &profile.join("deps"))?;
        }
    }
    Ok(())
}

fn copy_into(file: &Path, folder: &Path) -> io::Result<()> {
    let name = file.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    fs::copy(file, folder.join(name)).map(|_| ())
}
