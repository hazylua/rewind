# Building rewind

You need Visual Studio 2022 or its Build Tools with the C++ workload, LLVM (for `libclang`, with `LIBCLANG_PATH` set to its `bin` folder) and [rustup](https://rustup.rs), which installs the pinned Rust version on the first build. Then, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File tools\fetch-ffmpeg.ps1
cargo build --release
```

The script downloads one pinned FFmpeg build, checks its SHA-256 and unpacks it to `third_party\ffmpeg`. The build copies its DLLs next to the programs in `target\release`.

The specification is in [PROMPT.md](PROMPT.md) and the technical plan, with every measurement, in [PLAN.md](PLAN.md).

## YouTube

Google only lets an app upload if the app is registered, so a build needs its own OAuth client. Without one, everything else works and the upload button is left out. To make a client:

1. Create a project in the [Google Cloud console](https://console.cloud.google.com/projectcreate) and turn on the [YouTube Data API v3](https://console.cloud.google.com/apis/library/youtube.googleapis.com) in it.
2. Set up the [consent screen](https://console.cloud.google.com/auth/overview) for external users. Under Data access, add the scope `https://www.googleapis.com/auth/youtube`, which covers uploading and playlists. Under Audience, add the Google accounts that will upload as test users.
3. Create a [client](https://console.cloud.google.com/auth/clients) of the type Desktop app.
4. Set `REWIND_YOUTUBE_CLIENT_ID` and `REWIND_YOUTUBE_CLIENT_SECRET` to its ID and secret when building. GitHub's builds take them from repository secrets with the same names.

The ID and the secret end up in the program, where anyone can read them. [Google expects that](https://developers.google.com/identity/protocols/oauth2#installed) of desktop apps. They identify the app and give no access to an account.

While the consent screen is in testing, only its test users can sign in, and [Google ends each sign-in after seven days](https://support.google.com/cloud/answer/15549945). rewind then opens the browser again at the next upload. Once the app is published, anyone can sign in, but Google shows a warning and allows at most 100 users until it has verified the app.

rewind keeps the sign-in in the file `youtube-token` in its data folder, encrypted by Windows for your user. Signing out deletes it and asks Google to revoke it.

## Text

Everything rewind shows or prints is in [en.toml](../rewind/locales/en.toml), and the installer's own text in [en.isl](../tools/installer/locales/en.isl). The code only names the key, as in `message!("clips.none")`. A test fails if the code uses a key the file doesn't have, passes other values than the text names, or leaves a text unused. The test tools below print English of their own.

## Test tools

Every pull request is formatted, linted, tested and packed on GitHub with [checks.yml](../.github/workflows/checks.yml). GitHub runs `check_game_capture` only when a pull request changes game capture, with [game-capture.yml](../.github/workflows/game-capture.yml), which can also be started by hand. The other tools below need a window, a graphics card or a game, so they only run on a PC:

- `framecounter` opens a window that draws its own frame number 60 times per second.
- `check_frames clip.mp4` reads those numbers back out of a recording, or out of all segments if you give it the buffer folder, and lists every missing one. It counts repeats, which are normal on Windows versions that deliver a frame on every monitor refresh.
- `check_sound clip.mp4` compares the clicks in a recording of `framecounter --click` with the frames they belong to, and fails if any is more than one frame off. The clicks are too quiet to hear. If `framecounter` stutters, for example while another window opens over it, its own clicks are off too.
- `check_encoders` tries every video encoder on this PC in the order rewind does, and prints how long each takes per frame. rewind uses the first one that works, and Settings shows which.
- `check_stepping 60` records a running `framecounter` for 60 seconds, steps through all of it in both directions, jumps around in it, and fails if any number is missing, repeated or wrong. It prints how long the steps took. With a title after the seconds, it records that window with game capture instead, for example one of `test-game`.
- `test-game` draws its frame number with Direct3D 11 or 12, at any frame rate, and prints how long each Present took. `--load` keeps the graphics card busy.
- `check_game_capture` records `test-game` with game capture at several frame rates, sizes and formats, and fails if a frame is missing, repeated or wrong. Above the speed the PC can copy, it fails if a lost frame isn't counted. `--overlays` runs it beside a stand-in for another program's overlay instead. `--own-d3d12 third_party\direct3d12` makes the game use its own copy of Direct3D 12, which `tools\fetch-direct3d12.ps1` downloads. `--warp` draws without a graphics card, `--hidden` without a window, and `--encode` checks the finished recording. Build everything first with `cargo build --workspace`.
- `zero_copy_test` takes the same options as `rewind record`, runs for 10 s by default and fails if frames can't go straight to the hardware encoder as textures. It supports NVIDIA and AMD adapters.

## Release

`tools\package.ps1` builds rewind and packs it with FFmpeg and all license texts into the portable zip in `target\package`, which runs on a PC without any developer tools. With `-Installer` it also builds the install wizard from [rewind.iss](../tools/installer/rewind.iss), which needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6.6 or later. For a release, change `version` in `Cargo.toml` and push a tag with it, like `v0.1.0`. GitHub then packs both, installs, updates and uninstalls rewind, and makes a [draft release](../.github/workflows/release.yml), which is public once you publish it.

## FFmpeg

rewind uses FFmpeg's shared libraries under the LGPL version 3, from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds), release `autobuild-2026-11-30-12-45`, file `ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip`. The matching source is [FFmpeg commit 945159fc5b](https://github.com/FFmpeg/FFmpeg/commit/945159fc5b). The license text is in `third_party\ffmpeg\LICENSE.txt`, and the GPL that it builds on in [tools/licenses](../tools/licenses/GPL-3.0.txt).
