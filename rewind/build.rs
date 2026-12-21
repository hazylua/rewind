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

    // OUT_DIR is somewhere below target/<profile>/build; how deep depends on the
    // cargo version.
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?);
    let profile = out
        .ancestors()
        .find(|folder| folder.ends_with("build"))
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::NotFound)?;
    for entry in fs::read_dir(ffmpeg.join("bin"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "dll") {
            let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            fs::copy(&path, profile.join(name))?;
        }
    }
    // Test programs run from other folders. Cargo puts link search paths inside
    // target on their PATH.
    println!("cargo:rustc-link-search=native={}", profile.display());
    Ok(())
}
