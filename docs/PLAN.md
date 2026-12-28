# rewind: plan before code

Checked 2026-12-21 against crates.io and the downloaded crate sources.
Suggested effort for this step: high. Next step (milestone 1): high.

## Decisions that need your reply

1. **Two more crates for the log file:** `tracing-subscriber` 0.3.24 (formatting,
   filters) and `tracing-appender` 0.2.6 (a non-blocking file writer, so logging
   never stalls capture). `tracing` alone can't write a file. OK to add?
2. **Performance budget:** a relative target on whatever machine runs it (CPU
   under about 3%, game frame times unchanged), no named hardware.
3. **Approved:** the `core` crate is `rewind-core`, since `core` would shadow
   Rust's built-in crate.

Everything else below follows the prompt as written.

## Crate versions

| Crate | Version | Note |
| --- | --- | --- |
| windows-capture | 2.0.1 | Uses `windows` ^0.62.2 |
| windows | 0.62.2 | Pinned to match windows-capture and wasapi (newest is 0.101) |
| wasapi | 0.28.0 | `windows` ^0.62.2; has process loopback and per-packet QPC timestamps |
| ffmpeg-next | 9.1.0 | Maintenance mode, no safe hardware API |
| ffmpeg-sys-next | 9.1.1 | Its build script recognizes FFmpeg up to 9.1, though the README still says "3.4 til 8.0"; bindgen 0.73 needs libclang |
| eframe / egui | 0.38.1 | wgpu ^30 and winit ^0.30.13 come with it |
| crossbeam-channel | 0.5.17 | |
| serde | 1.0.230 | |
| toml | 1.2.3 | |
| global-hotkey | 0.11.0 | Uses `windows-sys`, a separate crate, so no clash with `windows` |
| tray-icon | 0.28.0 | Same |
| rfd | 0.18.0 | Same |
| tracing | 0.1.45 | |
| anyhow / thiserror | 1.0.105 / 2.0.21 | |
| serde_json | latest 1.x | `self-egui/gen` only |

`cargo tree -d` will list duplicate `windows-sys` versions from the tauri
crates. Those don't cross our API boundary. The check that matters is one
`windows` version.

## FFmpeg build

- BtbN/FFmpeg-Builds, `ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip`, pinned to
  one dated `autobuild-*` release rather than the rolling `latest` tag.
  `tools/fetch-ffmpeg.ps1` downloads that exact file, checks its SHA-256,
  unpacks it to `third_party/ffmpeg/` and sets `FFMPEG_DIR`. The README names
  the file.
- Why 8.1: it's the oldest branch BtbN still builds, and the crate's build
  script recognizes it. The README's "tested up to 8.0" looks stale. If 8.1
  doesn't build, fall back to an 8.0 autobuild.
- Their LGPL variant builds with `--enable-version3`, so it's LGPL v3. AMF is in
  their build scripts. NVENC and QSV are standard in their builds; milestone 1
  confirms all three with `ffmpeg -hide_banner -encoders`.
- Media Foundation encoders (`h264_mf`, `hevc_mf`): their build scripts don't
  name them. FFmpeg detects them by itself when the Windows headers are present,
  so they're probably in, but this is unverified. Milestone 1 checks with
  `ffmpeg -hide_banner -encoders | findstr _mf`. If they're missing, there is no
  software fallback and the UI says so, as the prompt allows.
- What you install once: Rust stable MSVC, Visual Studio Build Tools (C++
  workload), LLVM for libclang (`winget install LLVM.LLVM`, then
  `LIBCLANG_PATH`).

## Capture and the shared device

`windows-capture` can use our device. `graphics_capture_api::GraphicsCaptureApi::new`
is public and takes an `ID3D11Device`. Only the convenience `start()` makes its
own device. So:

- We create the device ourselves on the captured monitor's adapter (by LUID),
  with BGRA, VIDEO_SUPPORT and multithread protection.
- We run the capture thread ourselves, about 40 lines in `ffi::wgc`: WinRT init,
  dispatcher queue, message loop. This mirrors what `start()` does.
- We get the API-support checks for free (`is_border_settings_supported` and
  others).

Risk: the frame pool is created with one buffer. While our callback holds a
frame, the compositor has nowhere to put the next one. The callback only queues
a GPU copy and returns, which takes microseconds, but that has to be measured.
Milestone 1 records `framecounter` and checks for missing numbers. If frames go
missing, we create the frame pool ourselves with 2 or 3 buffers through
`windows`, which costs about 100 more lines in `ffi::wgc`.

## Workspace and modules

```
rewind/
  Cargo.toml                 workspace; LICENSE (PolyForm NC); README.md
  tools/fetch-ffmpeg.ps1
  rewind-core/src/           no windows or FFmpeg deps; all tests here
    time.rs                  Ticks (100 ns, QPC-based), conversions to 90 kHz and samples
    index.rs                 SegmentIndex, FrameEntry { ticks, number, keyframe, repeat }
    ring.rs                  segment ring, eviction, pin leases, disk cap
    snap.rs                  keyframe snapping for fast export
    audio_map.rs             which segment an audio packet belongs to
    settings.rs              Settings model, validation, disk-size estimate
  rewind/src/
    main.rs
    config.rs                TOML load and save
    logging.rs               tracing to the log file
    error.rs                 user-readable error types
    capture/                 thread, target list, target lifecycle, texture ring
    encode/                  thread, encoder choice, segment writer (one muxer per segment)
    buffer/                  thread that owns every file, uses rewind-core::ring; recovery
    review/                  thread on its own device, decoder, GOP cache, frame-accurate seek
    export/                  fast.rs, exact.rs
    audio/                   loopback capture, silence fill, AAC encoder feed
    hotkeys.rs, tray.rs
    app/                     eframe App: frame (sidebar), timeline, viewer, clips, settings
    ffi/                     the only unsafe code here: ffmpeg.rs, d3d.rs, wgc.rs, game.rs
  game-link/src/lib.rs       the memory that rewind and game-hook share
  game-hook/src/             DLL loaded into the game: detour, Direct3D 11 and 12, textures
  code-patch/src/            patches the start of a loaded function beside other programs
  test-game/src/             draws numbered frames for check_game_capture
  test-overlay/src/          stand-in for another program's overlay in test-game
  framecounter/src/main.rs   eframe window drawing its frame number at vsync
  self-egui/                 LICENSE, README, DESIGN_SYSTEM_VERSION, fonts/
    src/                     tokens.rs (generated), theme.rs, widgets/
    gen/src/main.rs          reads designs/systems/self, writes src/tokens.rs
```

## Timestamp model

- **One clock.** Ticks of 100 ns on QPC. WGC's `SystemRelativeTime` and WASAPI's
  per-packet QPC position are both in these units. `wasapi`'s `BufferInfo.timestamp`
  exposes the second; I checked the source.
- **Origin.** The first video frame's ticks when the buffer starts, t0. Frame
  numbers count from there and never change.
- **Video PTS.** `ticks - t0`, kept at full precision in the index. In MPEG-TS it
  becomes 90 kHz, which loses nothing that matters because frames are at least
  about 4 ms apart.
- **Repeat frames.** Inserted only at a segment boundary with no new frame,
  flagged `repeat`, and skipped by stepping and numbering.
- **Audio.** 48 kHz stereo, one AAC encoder for the whole buffer, 1024-sample
  frames. The first packet's QPC position anchors the sample count to t0.
  - When a packet's QPC position is more than one AAC frame ahead of the running
    sample clock (silence or a discontinuity flag), the gap is filled with
    zeros.
  - When it's behind by more than 20 ms, samples are dropped. That should be
    rare and is logged.
  - The encoder's initial padding goes into the export's edit list.
- **Segment cuts.** On the first video keyframe at or after 2 s. Audio packets go
  to the segment their PTS falls in (`rewind-core::audio_map`).

## Pin, eviction and disk cap

Each segment is in one of five states:

| State | Means | Leaves when |
| --- | --- | --- |
| Writing | Encoder is filling it; not in the index | Closed and renamed: Live |
| Live | In the ring, no leases | A lease covers it: Pinned. Oldest and over length: Deleting |
| Pinned | One or more review leases | Last lease dropped: Live (and evicted at once if over length). Disk cap hit and it's the oldest pinned: Deleting, plus a UI notice |
| Deleting | Out of the index, file still on disk | Delete succeeds (retried while review has it open): Gone |
| Gone | File removed | — |

- A lease is held for the in/out selection, or for the playhead segment ±30 s
  when there is no selection. It is dropped when the selection clears or the
  window hides.
- The disk cap counts every file on disk, Deleting ones included.

## Test plan

| Criterion | How it's checked |
| --- | --- |
| Ring, eviction, pins, disk cap | `rewind-core` unit tests, including the state machine above |
| Time-to-frame with variable frame durations | `rewind-core` unit tests on irregular sequences |
| Keyframe snapping (outward) | `rewind-core` unit tests |
| Audio packets at segment boundaries | `rewind-core` unit tests |
| Every frame captured once | `framecounter` recorded 60 s, stepped through by hand; plus a log check counting missing numbers |
| Frame-accurate seek and export | Same recording: export frame A to B, check first and last numbers |
| Step timing (16 / 150 ms) | Log timer from keypress to frame on screen, p95 over 200 steps |
| A/V offset under one frame | Clap-and-flash clip, measured in the export |
| Lost frames = 0 | Log counters (channel full, encoder late), 5 min recording |
| CPU under about 3%, PresentMon p99 within 1 ms | Manual A/B runs on your PC (with and without rewind), results in the milestone 8 report |
| Settings persist and apply | Manual: change, restart, compare; length applies live |
| Target lifecycle | Manual: minimise, resize, close and reopen the game |
| Hotkeys hidden, tray quit | Manual |
| Startup recovery | Manual: kill the process mid-recording, restart, check the index |

## Risks and open questions

- The frame pool has one buffer (above). Measured in milestone 1.
- Process loopback on Windows 10 before build 20348 isn't documented. We try it
  at runtime and fall back, so it costs nothing to find out.
- Hardware encoders' rate control assumes a fixed frame rate. With variable
  timestamps, NVENC and the others still encode correctly, but bitrate control
  can drift. We set a 1/10,000,000 time base with a frame-rate hint of the
  monitor's refresh and watch segment sizes.
- HEVC exact cut is the most likely to fall back to a full re-encode, because of
  parameter-set mismatches.
- `self-egui`'s tokens come from the designs repo, so `gen` needs a local designs
  checkout path. The generated file is committed, so building rewind doesn't
  need designs.

## Milestone 1 findings

Measured on Windows 10 build 19045 with a Radeon RX 7700 XT and a 144 Hz monitor.

- **The one-buffer frame pool loses frames on a busy GPU.** At about 75% GPU load
  Windows delivered 355 frames in 6 s with one buffer and 725 with three, and
  `lost` stayed 0 because the missing ones never reached us. `ffi::wgc` creates
  its own free-threaded pool with three buffers. windows-capture still lists
  windows and checks what Windows supports.
- **Windows delivers a frame on every monitor refresh here**, even for a window
  that doesn't change. A 60 fps game on a 144 Hz monitor is recorded with every
  picture two or three times. Milestone 2 has to flag these as repeats, or
  stepping shows them.
- **D3D11 work waits for the game.** Everything D3D11 submits, its video
  processor included, runs on the graphics queue. At about 95% load a single copy
  waited up to 55 ms there and half the frames were lost. GPU priorities barely
  helped: "high" did nothing and "realtime" still lost a third. A D3D12 compute
  queue is separate hardware on AMD and isn't slowed: a copy or a conversion takes
  under 0.2 ms at any load. `ffi::d3d` does both there. Capture and the encoders
  still need the D3D11 device.
- **Frames have to stay on the GPU.** Uploading frames from CPU memory waits on
  the graphics queue too. The recorder now hands textures to NVENC and AMF, and
  goes through the CPU only for the other encoders.
- **AMF can't use QVBR.** It analyses each frame on the graphics queue, which held
  the encoder to about 25 fps under load. Its quality level also runs the other
  way from every other encoder's: 20 looked worse than 30. `vbr_peak` with `qmin`
  gives constant quality below a maximum bitrate and doesn't wait.
- **AMF hangs on D3D11 textures shared with an NT handle.** The older
  `D3D11_RESOURCE_MISC_SHARED` works.
- **The FFmpeg build has every encoder the plan needs**, including `h264_mf` and
  `hevc_mf`. The pin is a month-end build, because BtbN deletes daily ones after
  about two weeks.

## Milestone 2 decisions

- **Repeats are found by comparing pixels** with the last new picture, on the
  compute queue. They are still encoded, with their own time, and flagged in the
  index. A repeat has the number of the picture it repeats.
- **The save hotkey cuts the current segment first**, so a clip ends at the key
  press and not up to two seconds before it.
- **A pause drains the encoder and opens a new one.** Encoders keep the last frames
  until more arrive, and draining is the only way to get them out. The segment is
  complete as soon as the game is minimised or closed.
- **Clips are copied on a thread of their own**, holding a lease on their segments.
  A long copy would otherwise block the buffer thread, and the encoder behind it.
- **Clips take their times from the index**, since MPEG-TS rounds them to
  1/90000 s.
- **Every start empties the buffer folder** until startup recovery exists
  (milestone 9). A lock file keeps a second rewind out of a folder in use.
- **There is no window yet**, only a message loop for the hotkey. eframe shows its
  window briefly before it can be hidden, which could take the focus from a game,
  and there is nothing to show in it before milestone 3.

Measured beside Path of Exile 2 at 1080p on a 144 Hz monitor: 5,748 frames in
40 s, none lost, at about 0.9% of all cores. The comparison flagged 1,220 of them
as repeats. In a `framecounter` recording the flags match the numbers exactly.

## Milestone 3 decisions

- **Review decodes on the CPU**, with four threads, instead of on its own D3D11
  device. Beside Path of Exile 2 the GPU decoded quickly, but copying a picture
  back waited for the game's graphics queue: 17 ms on average and up to 140 ms, so
  playback kept skipping. FFmpeg's D3D12 decoder copies on another queue, but it
  failed on these recordings ("No space for new Reference frame"). The CPU needs
  about 3.4 ms per 1080p frame, spread over the threads, and can't get in the way
  of capturing or encoding. Milestone 8 can look at the GPU again.
- **Frames are found by their position in the segment**, which goes through the
  decoder in place of the time. That is exact, whereas MPEG-TS rounds times.
- **The recorder runs on a thread of its own** with its own message loop, since
  eframe needs the main thread. The hotkey doesn't depend on the window.
- **Closing the window minimises it** until there is a tray icon (milestone 9) to
  bring a hidden one back.
- **Above 2x only keyframes are shown.** So was reverse playback, until milestone 4
  added the cache of decoded frames it needs.
- **swscale scales and converts pictures** for the window, through `ffmpeg-next`'s
  `software-scaling` feature. The FFmpeg build already had it.

Measured beside Path of Exile 2 at 1080p on a 144 Hz monitor for 45 s: 6,455
frames, none lost. Of all cores, rewind used about 9% while playing live, 0.8% with
playback paused and 1% minimised.

## Milestone 4 decisions

- **The cache holds frames as YUV 4:2:0 in the size of the preview**, about 1 MB
  each in a window of usual size, and at most 256 MB. When it's full, the frames
  farthest from the playhead go. It only exists while the window is open and
  playback is paused or going backwards.
- **While paused, the whole group around the playhead is loaded**, then the one
  before it in the first third, or the one after it in the last third. Loading
  stops as soon as there is a command.
- **Every step is carried out**, also when the key repeats faster than pictures can
  be decoded. Drags still skip to the newest position.
- **A click on a repeat shows the picture it repeats**, with that picture's number
  and time. The playhead stays where it was put.
- **Reverse playback up to 2x reads from the same cache**, so it's no longer limited
  to keyframes.
- **`check_stepping` is the acceptance test.** It uses the recorder and the review
  thread as the window does, and reads the numbers from the pictures.

Measured: 60 s of `framecounter` on a 144 Hz monitor beside Path of Exile 2 gave
3,600 numbers, each shown once and in order in both directions, and 100 jumps
showed the right picture. In the window, with 1080p game footage at up to 144 new
frames per second, 400 steps with the key held took 11.6 ms (median) and 15.4 ms
(p95) from the key press to the picture on screen, and at most 40 ms. Decoding a
whole group of 144 frames takes about 140 ms. A step pressed while a click is
still loading its own group has to wait for that first, and took up to 212 ms.

## Milestone 5 decisions

- **Both marked frames are in the clip.** A mark on the wrong side of the other one
  starts a new selection, and a handle stops at the other handle.
- **The selection is held instead of what is around the playhead**, while the buffer
  is on screen or the save dialog is open over it. If part of it is gone by the time
  of the export, the export fails and says so.
- **The window shows the range the file will have** before the export, since copying
  goes from keyframe to keyframe. Exact cuts are milestone 9.
- **The clips folder is the list.** Nothing else is stored, so clips that were
  renamed, moved or deleted elsewhere are right at once. The folder is read once a
  second while the window is visible, and only new or changed files are opened.
- **A clip looks like a buffer that doesn't grow.** Its index comes from the MP4
  header, split at keyframes into parts of about two seconds, so the timeline, the
  player and the cache are the same code. The file is only open while it's read.
- **Clips say which frames are repeats** in a metadata tag, `rewind_repeats`, with one
  hexadecimal digit for four frames. MP4 has no field for it. In files without the
  tag every frame counts as new.
- **Clips say what they were recorded from** in another tag, `rewind_title`, with the
  window's title. The list groups by it. Clips without the tag are grouped by the
  title in the file name, if the name still ends with the date and time rewind gave it.
  Titles are compared as they look in a file name, so both kinds share a group.
- **A group is at most four and a half rows high** when there is more than one, and
  scrolls inside. The half row shows that there is more. At its end the wheel goes on
  with the whole list.
- **Clips are deleted into the Recycle Bin, without a question**, since they can be
  brought back from there. Windows asks by itself when it would delete the file for
  good. The open clip is closed first, and the deletion waits until its file is.
- **Files with reordered frames (B-frames) are refused** with a message. rewind never
  writes them, and stepping relies on frames being stored in the order they are shown.
- **Below 1024 points the sidebar is a drawer** behind a Menu button, as in SELF.
  Settings joined it in milestone 6.

Measured beside Path of Exile 2 at 1080p on a 144 Hz monitor for 45 s: 5,551 frames,
none lost. Playing a clip while recording took 6% of all cores. 120 steps in the clip
with the key held took 18.1 ms (median), 21.6 ms (p95) and at most 42.5 ms from the
key press to the picture on screen.

## Milestone 6 decisions

- **Settings apply together**, with Apply, so that several changes ask once. What is
  wrong is said beside each field while typing, and nothing applies until it's right.
- **Length, disk limit, clips folder, hotkey and what it saves apply live.** All
  others change the format of the video or where it is, and start a new buffer.
- **A new buffer is a new session**: recorder, review threads, timeline and marks are
  all replaced, because segments are numbered from zero again. The new one starts
  once nothing has the old one's files open.
- **"Save current buffer" comes before everything else.** If saving fails, the buffer
  and the settings stay as they were. While the game isn't on screen, the dialog only
  says so, since a new buffer couldn't start.
- **After an error, recording can start again** from the settings, with or without
  changes. That way a wrong adapter name can be corrected in the window.
- **Saving the settings file replaces it**, through a second file and a rename.
  Comments in it are lost.
- **There is no sound setting yet**, because there is no sound until milestone 7.

## Milestone 7 decisions

- **Process loopback works on Windows 10 build 19045**, although it's only documented
  from 20348. If opening it fails, the default device's loopback takes over, and the
  window says so. Once the game's own sound has worked, an error never switches to
  recording everything.
- **The game's sound is moved 17 ms earlier.** Process loopback dates sound 13 to
  22 ms later than the device does, depending on when it was started. Measured over
  eight starts with the same clicks in both. That leaves an error of about 5 ms.
- **The first block after a start or a pause is placed exactly.** Later blocks follow
  the clock by one sample per block at most, so that a sound device that runs fast or
  slow never adds up to an offset. The plan was to correct 21 ms at once, which is
  more than a frame and can be heard.
- **A finished segment waits for its sound while the next one takes pictures.** Sound
  comes up to 60 ms after its picture, and waiting would lose frames. After 200 ms
  the rest is filled with silence.
- **Pictures set the pace for playback.** The sound for each moment is chosen by when
  the device will play it, and jumps only if it's more than 20 ms off.
- **Live is silent.** The game itself can be heard then.

Measured with `framecounter --click`, sound against picture:

| What | Offset |
|---|---|
| 45 s in the buffer | -9.1 to +7.5 ms |
| Exported clip of 25 s | first click -3.9 ms, last +6.4 ms |
| Sound of all programs instead | -6.3 to +5.7 ms |
| Playing that clip | 1.6 ms early |

Most of the spread is `framecounter`'s own: its frames reach the monitor 16 to 26 ms
after they are due. Beside Path of Exile 2 at 1080p, 3,846 frames in 30 s, none lost.

## Milestone 8 decisions

- **An encoder has to encode a frame before it's used.** Some open without an error
  and fail at the first frame. Then the next one gets its turn.
- **After a pause the same encoder opens again.** What another one encodes can't be
  joined to what is in the buffer.
- **When only software is left, the window says so**, because that can slow the game.
- **The ring grows when the encoder is held up**, from 9 textures to at most 27, about
  180 ms at 144 Hz. In one of the runs below a single stall of about 140 ms lost 12
  frames. It didn't come back, not even with a busy disk or a compile, so its cause is
  unknown. Steps over 20 ms are now logged with their name.

`check_encoders` on the Radeon RX 7700 XT, 1080p, time per frame:

| Encoder | Hand-off | H.264 | HEVC |
|---|---|---|---|
| AMF | texture | 1.6 ms | 1.6 ms |
| AMF | main memory | 9.9 ms | 9.9 ms |
| Media Foundation | main memory | 5.9 ms | doesn't work |

NVENC and QSV fail here as they should, and the next encoder takes over.

Budget, hidden beside Path of Exile 2 at 1080p on a 144 Hz monitor:

| Target | Result |
|---|---|
| Under 3% of all cores over 5 minutes | 1.05% over 5 minutes, 0.84% over 9 |
| No lost frames | 12 of 46,728 in one stall, 0 of 81,256 in the longer run. Both before the ring could grow; forced stalls of 140 ms lose none now |
| Textures without a CPU copy | yes |
| Steps under 16 ms, 150 ms at worst | median 1.4 ms, longest 25 ms |
| Game frame times within 1 ms | median the same, slowest 1% not worse, see below |
| 1440p | not measured, no such monitor here |

Frame times of Path of Exile 2, measured with PresentMon 2.6.1 in four runs of 45 s
without rewind and four with it hidden, taking turns. The character stood still in a
town. Ranges are over the four runs:

| | Without rewind | With rewind |
|---|---|---|
| Median | 8.91 to 8.97 ms | 8.90 to 8.94 ms |
| 99th percentile | 19.1 to 19.7 ms | 17.6 to 17.9 ms |
| Longest | 24.2 to 26.4 ms | 23.7 to 25.7 ms |
| GPU busy per frame | 8.66 to 8.68 ms | 8.93 to 8.95 ms |

The GPU has about 0.3 ms more to do per frame, which didn't make frames slower here.
Why the 99th percentile is lower with rewind isn't known.

## Milestone 9 decisions

- **Each segment has its index in a file beside it**, because the video alone has
  neither the exact times nor the repeats. It's written before the segment gets its
  final name, so a segment that has its name is complete. Text that was cut off, or a
  file of another size, is refused.
- **rewind goes on with an old buffer if it could have recorded it itself:** the same
  window title, and the same parameter sets for picture and sound. Otherwise it's
  deleted, as it was at every start before. A new buffer for changed settings always
  starts empty, because the user was asked.
- **The timeline is a close-up that only moves while the picture is live.** Otherwise it
  would slide away under the pointer, since the buffer keeps growing at one end and
  losing its oldest part at the other. It shows as many seconds as fit with one picture
  per segment. While it plays, it turns a page when the playhead reaches the edge.
- **The gap between two runs is one second on the timeline.** A real gap of a night
  would make the timeline useless.
- **A label shows the date and time each run started.** They're in `runs.txt` beside the
  segments, as local time. A label goes when the run's first segment is deleted.
- **An exact cut only encodes its start.** The prompt asks for the first and the last
  group. There are no B-frames, so no frame needs a later one, and the last group can
  stop at the chosen frame without losing quality.
- **The start is joined to the copy only if the parameter sets are equal.** Otherwise
  the whole selection is encoded, with the progress in the footer. With AMF they were
  equal for H.264 and HEVC. The tests cover the other way with Windows' encoder.
- **Fast stays the default**, since it doesn't use the encoder beside the game.
- **The icon beside the clock saves and stops through the recorder**, not through the
  window's code. Without the icon, closing the window minimises it as before.

Measured on the Radeon RX 7700 XT:

| What | Result |
|---|---|
| rewind killed after 11 s | all 5 finished segments back, frame numbers go on |
| Exact cut, H.264, marked 589 to 734 | those frames, none missing, 45 of 307 encoded |
| Exact cut, HEVC, marked 566 to 711 | those frames, none missing, 68 of 317 encoded, sound within 9 ms |
| Exact cut beside Path of Exile 2 | 15 of 146 encoded in about 0.5 s, no frame lost |

**Windows' software encoder doesn't open for 240 frames per second.** On such a monitor
without a hardware encoder nothing would have been recorded. The rate is only a hint,
so it's now at most 120 there. A test for the exact cut found this.

## Easier start

- **The program is chosen from the open windows on screen.** Minimised ones aren't
  listed, since the size of the video comes from the window. It's remembered by the
  name of its file and its title in `%LOCALAPPDATA%\rewind\last-program.txt`.
- **`rewindw.exe` is rewind without a terminal.** One program can't be both: Windows
  decides from the file whether to open a terminal, and `rewind run` prints results.
- **Starting with Windows waits without a window.** eframe shows every window for one
  frame, which could take the focus from a game that starts, and a window takes memory
  all day. Once the game has kept its size for five seconds, the window opens outside
  of the monitors, without the focus, and is hidden after that frame.
- **Windows' own list of programs says whether that's on** (the `Run` key of the user),
  so there is no second setting that could disagree. It's changed with `reg.exe`, which
  needs neither `unsafe` nor another crate.
- **Only one rewind is opened this way at a time.** Another start leaves a file that
  the first one looks for, and ends. With a title in the terminal there can be more.
- **Stopping keeps the buffer open.** Capture and encoder end, but the thread that keeps
  the buffer goes on, so exports and clips still work. Recording the same program again
  goes on with the buffer. Another program deletes it, so rewind asks first.
- **Auto-record reacts to a program that opens**, not to one that is open. What was open
  while something was being recorded is left alone until it opens again. Otherwise
  stopping would start the recording again five seconds later, and a game that crashes
  would lose its buffer to another ticked program in the background.
- **The ticked programs are in their own file**, not in the settings, because ticking one
  applies at once and the settings wait for Apply. Without that file, a rewind that starts
  with Windows ticks the program chosen last, which is what it recorded before.

## Download

- **The zip has everything rewind needs to run.** Microsoft's C runtime is built into
  the programs (`crt-static`), because a PC without the Visual C++ Redistributable
  couldn't start them otherwise. FFmpeg stays as separate DLLs, as its license asks.
- **The zip is portable because of `portable.txt`.** With that file beside the program,
  settings, buffer, logs and the DLL for games go into `data` there, and otherwise into
  AppData. The installer leaves the file out. Both can be on one PC: each has its own
  buffer, and the hotkey belongs to the one that started first.
- **The license texts of all crates are collected from their sources** when packing.
  Packing fails if a crate comes without one and isn't under Apache-2.0 or WTFPL.
- **The programs aren't signed**, so Windows may warn at the first start. A certificate
  costs money every year.
- **A tag only makes a draft release.** Publishing it stays a decision.

## Install wizard

- **Inno Setup makes it**, from one script and the same folder as the zip. GitHub's
  Windows machines have it already.
- **rewind is installed for one user**, in `%LOCALAPPDATA%\Programs\rewind`, so Windows
  doesn't ask for an administrator. Its data is per user too.
- **`rewind quit` ends a running rewind before its files are replaced.** Closing the
  window only hides it, and Windows doesn't let anyone write to a program that runs. It
  leaves a file that the first rewind looks for, and waits for its lock. A rewind in a
  terminal isn't ended: the wizard says to stop it.
- **An update leaves the start with Windows and the desktop shortcut as they are.** The
  wizard only offers what isn't there, because the settings can turn the first one off.
- **Uninstalling deletes data only after asking**, and only files with rewind's own
  names. A clips folder could be anywhere, also inside the buffer's.

## Updates

- **The latest release on GitHub is the newest version.** Drafts and prereleases don't
  count. The check is one request to GitHub's API, at the start and then once a day. A
  failed one is only logged, unless someone pressed "Check now". A rewind that was
  started for one window with `run` doesn't check.
- **The installer also updates the portable version**, with `/PORTABLE=yes`. It then
  leaves out the uninstaller, the shortcuts and the registry, and `portable.txt` and
  `data` stay. That way both have one path, and Inno Setup puts the old files back if
  something fails. rewind is portable for this if there is no uninstaller beside it.
- **rewind passes the installer its own folder and how to open it again**: `/DIR=` and
  `/START=--updated-from 0.3.0 --continue`. An older rewind runs a newer installer, so
  these options have to keep working. The installer opens rewind at its end even after a
  failure. The version in the option tells the new process whether it was updated.
- **`--continue` records the last program again if its window is open.** The buffer
  goes on after the gap.
- **An installer runs only if its SHA-256 is the one in GitHub's answer.** That finds a
  broken download. It doesn't protect against someone who can publish releases here.
- **WinHTTP and Windows' own SHA-256** do the work, so the only new crate is
  `serde_json`, which other crates already brought in.

## Uploads

- **`upload` knows no service.** It has the `Destination` trait (name, visibilities, title
  rules, sign-in, playlists, upload) and runs one upload at a time on its own thread. The dialog, the
  sidebar and the settings only use that. A file server is a second implementation, and
  `app::run` chooses which one the window gets.
- **`youtube` is the first destination.** Sign-in is part of an upload: if there is no
  usable token, the browser opens and the upload goes on afterwards. The same path covers
  a sign-in that Google has ended.
- **The browser hands the sign-in to a port on 127.0.0.1**, with PKCE and a random state,
  as Google asks of desktop apps. The scope is `youtube`, which also allows managing the
  account's videos: `youtube.upload` can neither list playlists nor add to them.
- **A clip that can't be added to its playlist still counts as uploaded.** The dialog says
  why beside the link, without Try again, which would upload the clip a second time.
- **Opening the dialog never opens the browser.** It loads the playlists only while a
  sign-in is saved. The last visibility and playlist are in `last-upload.txt` in the data
  folder.
- **Clips go up in parts of 8 MiB** with YouTube's resumable protocol. After a lost
  connection or a 5xx answer, rewind asks how much arrived and goes on from there. It
  gives up after eight failures in a row without progress.
- **The OAuth client comes from the build**, because this repository is public and GitHub
  scans it for secrets. A build without one has no upload button.
- **WinHTTP, DPAPI and Windows' random numbers** do the work, so there is no new crate.

## Picture quality

- **The bitrate limit follows the frame rate that is recorded**, with the same bits per
  frame as at 60. It was always the limit for 60 frames per second, so on a 144 Hz
  monitor each frame got less than half of that. In Path of Exile 2 at 1080p and high
  quality every recording sat at the 30 Mbit/s limit, and the quantizer averaged 35 in
  30 s of play and 31 in a shorter fight, where the quality setting asks for 20. The
  limit at 144 Hz is now 72 Mbit/s. Easy scenes stay below it, since the quality setting
  still says when to stop.
- **A frame-rate cap reaches the encoder too.** It was told the monitor's rate, and
  spent each frame's share of the limit as if none had been left out.
- **H.264 uses the High profile** with NVENC and AMF. FFmpeg's default is Main.
- **The preview is decoded in exactly the size it's shown in**, and drawn on whole
  pixels. It was up to 31 pixels too wide and high, and the graphics card scaled it a
  second time. While the window is being resized the old picture is stretched, and a new
  one is made once the size has stayed the same for 150 ms.
- **swscale scales with its bicubic filter**, on four threads. It's sharper than the
  bilinear one, and takes about as long per frame.

Measured on the Radeon RX 7700 XT with a 144 Hz monitor and no game running. Detail is
compared with the original frame scaled to the same size:

| What | Before | After |
|---|---|---|
| 1080p at 144 fps for 20 s, bitrate | 30.0 Mbit/s | 64.6 Mbit/s |
| Its average quantizer | 25.0 | 20.1 |
| Frames lost | 0 of 2,880 | 0 of 2,879 |
| A video player showing 62 to 84 fps, average quantizer | 35.4 and 36.6 | 29.2 and 28.9 |
| Detail kept in the paused preview, default window | 45% | 85% |
| CPU while the preview plays 1080p at 144 fps | 1.1 to 1.2 cores | about 1.5 cores |

**A program that draws fewer frames than the monitor shows still gets less than the
limit.** The encoder gives each frame a share for the monitor's rate, so at 62 to 84 fps
the recordings used about 32 of the 72 Mbit/s and didn't reach the quantizer of 20.

## Game capture

- **It's a second source of frames beside window capture**, for frames that never reach
  the screen. A DLL in the game copies each one into a texture that rewind can open.
  Encoding, the buffer and the window are the same for both.
- **`SetWindowsHookEx` loads the DLL**, on the thread of the game's window. It's the
  documented way, and anti-cheat software can see and refuse it. rewind doesn't try
  another one: it records the window instead and says why.
- **The DLL does nothing until rewind asks**, and passes every call on once rewind is
  gone. It stays loaded until the game ends, since unloading code that another thread
  may be running would crash the game.
- **It patches the start of dxgi's own functions**: Present, Present1, ResizeBuffers,
  ResizeBuffers1 and the two that make a swap chain for a window. For Direct3D 12 it also
  needs ExecuteCommandLists. The addresses come from the tables in the files on disk, so
  an entry that an overlay has replaced doesn't mislead it.
- **It leaves the table alone, because overlays watch it.** An earlier version replaced
  its entries. Steam's overlay looks at each new swap chain, took our function for the
  game's, patched it and overwrote its way back to dxgi. Ours led to dxgi, which Steam had
  patched before, so both called each other until Slay the Spire 2 ran out of stack.
- **Each function has two ways on.** The usual one runs whatever was patched there before,
  so overlays stay. If a call comes back while the same function runs on the same thread,
  it takes the other one: a copy of the original start, made from the file, which jumps
  past every patch. That ends any loop, and such a call never counts as a frame. An
  overlay that patches again whenever it sees a change then draws twice per frame.
- **If it can't be done safely, rewind records the window and says so**: for unknown code,
  a file that differs from the loaded one, or an overlay that cuts the hook off.
- **A swap chain doesn't tell which queue it was made with.** The hook watches one whole
  frame and takes the direct queue that the presenting thread used last, or else the last
  one of any thread. If that queue did nothing for a frame, the frame is counted as lost
  and the hook looks again. Direct3D 12 gives a game the same device twice, so a new swap
  chain can look like the old one and still have another queue. If an overlay runs around
  the hook, its queues don't count: their callers include the game's call of Present.
- **A game can bring its own Direct3D 12.** Its queues then run code from its own
  `D3D12Core.dll`, not from the copy in Windows that the hook patched first. The hook
  makes a queue on the game's device to find that code, and patches it as well.
- **It lets go of the game's device early**: before the window gets a new swap chain, and
  once the device is lost. Otherwise the game can't make a new one and ends.
- **With less than 128 KB of stack left it only passes the call on**, and the frame counts
  as lost.
- **Eight textures go around.** If none is free, the frame is counted as lost and the
  game doesn't wait. Each texture is replaced once it's free and the size has changed,
  so no frame is lost while the game is resized.
- **rewind waits for the copy on the processor, not on the graphics card.** It waits for
  the game's process at the same time. A wait on the graphics card for a game that
  crashed would never end.
- **A frame's time is when the game called Present**, but it's handed over only after
  Present succeeded. A game may get "still drawing" back and present the same one again,
  sometimes a hundred thousand times per second, so the copy is kept for the next try.
- **Another swap chain in the same window is only followed after 500 ms without the
  first**, so that an overlay with its own can't take over. A game that makes a new one
  loses the frames until then. They're counted once the new one is followed.
- **A swap chain made for DirectComposition doesn't name its window.** Godot games with
  Direct3D 12 make one, such as Slay the Spire 2. The hook follows it if its size is
  within 8 pixels of the window's inside when it's chosen: Godot makes a fullscreen window
  2 pixels wider than its frames. One that names the window goes first, so the hook waits
  500 ms before it follows one that doesn't, and never changes from the first kind to the
  second. An overlay's own swap chain can't be mistaken for the game's that way.
- **A frame that finishes after the game's window is gone counts as lost.** When a process
  ends, Windows can mark its copies as finished that never ran.
- **The DLL is copied to `%LOCALAPPDATA%\rewind\hook` first**, under a name with its
  version and contents. Games keep that copy open, so an update can replace the
  installed file. Copies that no game uses are deleted at the next start.
- **A game without frames yet is recorded as a window.** rewind changes to game capture
  with its first frame. After 15 seconds without one it says why, writes to the log what
  the hook saw instead, and goes on waiting.
- **The capture in use is always on screen**, and falling back to window capture also
  shows a Windows notification, since rewind is usually behind the game.
- **`game-link` is the memory both sides share**, in a crate without dependencies, so
  that they can't disagree about its layout.
- **The code is written from Microsoft's documentation.** OBS and HesteClips do the same
  under the GPL, so nothing is taken from them.

Measured on the Radeon RX 7700 XT with a 144 Hz monitor and `test-game` at 1080p. Each
recording went through the encoder and was read back with `check_frames`. The load is
`test-game --load`:

| Frames missing from about 7 s | Window | Game |
|---|---|---|
| 144 fps, Direct3D 11 and 12 | 168 and 167 of about 1,008 | 0 and 0 |
| 300 fps | 1,194 and 1,259 of about 2,100 | 0 and 0 |
| 60 fps beside the load | 152 and 178 of about 420 | 0 and 0 |
| 144 fps beside the load | 639 and 636 of about 1,008 | 0 and 0 |
| 300 fps beside the load | 1,631 and 1,704 of about 2,100 | 0 and 0 |

| Time in Present at 144 fps | Without | With game capture |
|---|---|---|
| Direct3D 11, median and 99th percentile | 106 and 190 µs | 143 and 303 µs |
| Direct3D 12, median and 99th percentile | 42 and 162 µs | 74 and 294 µs |

- **Three minutes at 300 fps lost none of 54,004 frames**, and three at 144 none of
  25,921. rewind used 3 to 8% of one core and stayed below 200 MB.
- **Without a frame limit the encoder can't keep up.** At 1,400 to 2,500 fps, 41 to 72% of
  the frames were lost and counted. The game itself ran at 1,420 instead of 1,880 fps
  with Direct3D 11, and at 1,530 instead of 2,050 with Direct3D 12.

`check_game_capture --overlays` runs the test game with a stand-in overlay that hooks in
seven ways, before and after rewind, and checks that no frame is missing, wrong or doubled.
`--load-file` loads another program's file into the test game. With the one of Steam's
overlay the old hook crashed it with Direct3D 11 and 12, and all checks pass now. That file
runs without a game from Steam there, so its window and shortcuts weren't tested.
