# rewind

A lightweight replay buffer for Windows. It keeps the last few minutes of a game in a rolling buffer, so a moment can be reviewed frame by frame on a second monitor and exported as a clip.

It's in development. The specification is in [docs/PROMPT.md](docs/PROMPT.md) and the technical plan in [docs/PLAN.md](docs/PLAN.md).

## Build

You need Visual Studio 2022 or its Build Tools with the C++ workload, LLVM (for `libclang`, with `LIBCLANG_PATH` set to its `bin` folder) and [rustup](https://rustup.rs), which installs the pinned Rust version on the first build. Then, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File tools\fetch-ffmpeg.ps1
cargo build --release
```

The script downloads one pinned FFmpeg build, checks its SHA-256 and unpacks it to `third_party\ffmpeg`. The build copies its DLLs next to the programs in `target\release`.

## Record a window

```powershell
target\release\rewind list
target\release\rewind record --window "part of the title" --seconds 60 --out clip.mp4
```

Settings come from `%APPDATA%\rewind\config.toml`, or the file given with `--config`. Without a file, the defaults in [settings.rs](rewind-core/src/settings.rs) apply. Recording to a file uses `codec`, `quality`, `custom_bitrate_mbps`, `keyframe_interval_ms`, `output_scale`, `frame_rate_cap`, `capture_cursor` and `capture_adapter`; the other settings are for the buffer. Logs go to `%LOCALAPPDATA%\rewind\logs`.

## Test tools

- `framecounter` opens a window that draws its own frame number 60 times per second.
- `check_frames clip.mp4` reads those numbers back out of a recording and lists every missing one. It counts repeats, which are normal on Windows versions that deliver a frame on every monitor refresh.
- `zero_copy_test` takes the same options as `rewind record`, runs for 10 s by default and fails if frames can't go straight to the hardware encoder as textures. It supports NVIDIA and AMD adapters.

## Limits

- Windows 10 2004 (build 19041) or later, x64. Games must run windowed or borderless.
- Capture sees what the desktop compositor shows, at most once per monitor refresh. A game rendering faster than the monitor has frames that never reach the screen, and nothing records those.

## FFmpeg

rewind uses FFmpeg's shared libraries under the LGPL version 3, from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds), release `autobuild-2026-11-30-12-45`, file `ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip`. The matching source is [FFmpeg commit 945159fc5b](https://github.com/FFmpeg/FFmpeg/commit/945159fc5b). The license text is in `third_party\ffmpeg\LICENSE.txt`.

## License

Anyone may use, change and share this for free for noncommercial purposes. Selling it or using it commercially is not allowed. The terms are [PolyForm Noncommercial 1.0.0](LICENSE).

Companies can ask for a commercial license at [hazylua@proton.me](mailto:hazylua@proton.me).
