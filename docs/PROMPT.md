# Project: lightweight replay buffer tool (`rewind`)

Follow the hazylua agent instructions (https://hazylua.dev/agents/, or AGENTS.md,
ARCHITECTURE.md and stacks/ in hazylua/agents on main). Where they conflict with
this prompt, this prompt wins.

## What we're building
A Windows desktop app in Rust that continuously records the last N minutes of a
game into a rolling buffer, and lets me review that buffer in a normal window on
a second monitor: scrub, step frame by frame, mark in/out points, export clips.
Think Steam's game recording timeline, minus the overlay, the library and the
sharing features. It must cost almost nothing while I'm playing.

The main use is frame-by-frame analysis: finding what went wrong in a moment
where one frame matters, such as a combo that dropped in a fighting game. Every
frame that reached the screen must be in the buffer exactly once, and stepping
must reach each of them. This outranks file size and convenience.

## Target
- Windows 11 and Windows 10 2004 (build 19041) or later, x64. Rust stable.
- Features that need a newer build are detected at runtime and degrade:
  - Process loopback audio is documented for build 20348+. Try it; fall back
    to device loopback and say so in the UI.
  - Turning off the yellow capture border needs build 20348+. On older builds
    the border shows.
- Games running windowed or borderless. One capture target at a time (a window
  or a monitor, picked from a list).

## License
The whole repository is non-commercial, like hazylua/designs, in every version:
- `LICENSE` at the root: PolyForm Noncommercial 1.0.0, first line
  "Required Notice: Copyright Yago (https://github.com/hazylua)".
- Every crate's Cargo.toml: `license = "PolyForm-Noncommercial-1.0.0"`,
  `publish = false`.
- README: a License section saying anyone may use, change and share it for free
  for noncommercial purposes, selling or commercial use is not allowed, and
  companies can ask for a commercial license at hazylua@proton.me.
- Third-party files keep their own licenses, each license file beside them:
  the bundled fonts (SIL OFL 1.1) and the shipped FFmpeg DLLs (LGPL, with a
  note in the README saying where the matching FFmpeg source is).

## Out of scope
In-game overlay, exclusive fullscreen, HDR, webcam/mic,
editing beyond trimming, a RAM buffer, Linux/macOS. Loading a DLL into the game is only for game
capture, which is off until the user accepts its warning.

## Stack
- Capture: `windows-capture` (Windows.Graphics.Capture), `windows` where that
  wrapper falls short. `windows-capture` 2.0 creates its own D3D11 device on the
  default adapter, without video support, with a one-buffer frame pool. If it
  can't take our device (see Capture below), call WGC directly through `windows`
  and say so in the plan.
- Pin `windows` to the same minor version `windows-capture` and `wasapi` use
  (0.62 today), so D3D11 types are one type across crates. Check with
  `cargo tree -d`.
- Audio: `wasapi`.
- Encode/mux/decode: `ffmpeg-next` + `ffmpeg-sys-next`. `ffmpeg-next` has no
  safe hardware-context API, so D3D11VA encode and decode go through
  `ffmpeg-sys-next` in the FFI module.
- FFmpeg: a pinned LGPL shared build (7.1 or 8.0, win64, e.g. from
  BtbN/FFmpeg-Builds), located with `FFMPEG_DIR`, DLLs shipped next to the exe.
  No GPL components. Software fallback encoder: Media Foundation (`h264_mf`,
  `hevc_mf`) if the build has it, otherwise none and the UI says so.
- UI: `eframe`/egui. Use eframe's own wgpu re-export, DX12 backend. Don't add
  `wgpu` separately.
- Also: `crossbeam-channel`, `serde` + `toml`, `global-hotkey`, `tray-icon`,
  `rfd`, `tracing` + `tracing-subscriber` + `tracing-appender`,
  `anyhow`/`thiserror`.
- `serde_json` is allowed in `self-egui/gen` only (token generation).
- Ask before adding any other direct dependency. Transitive and dev
  dependencies don't need asking.

## Workspace
- `rewind-core`: no `windows` or FFmpeg dependency. Segment index, eviction, pinning,
  disk cap, time-to-frame mapping, keyframe snapping, settings model. All
  timestamps are integer ticks. `cargo test -p rewind-core` runs anywhere.
- `rewind`: the app.
- `framecounter`: a small test window that draws its own frame number, large,
  at a fixed 60 fps. The frame-accuracy acceptance tests record it.
- `self-egui/`: SELF for egui (see UI looks). Kept separate so it can move to
  the designs repo later as is.
- `unsafe` lives only in `ffi::{ffmpeg, d3d, wgc}` with a safe API and a
  `// SAFETY:` comment on each block. `#![deny(unsafe_code)]` everywhere else;
  clippy `undocumented_unsafe_blocks` on.

## Architecture
Threads connected by bounded channels:
1. Capture: receives WGC frames, copies each into an app-owned texture ring on
   the GPU before the callback returns, and forwards it with WGC's own frame
   timestamp. The callback never blocks.
2. Encode: encodes video and AAC audio, writes segments.
3. Buffer: owns the segment ring, its index and every segment file.
4. Review: decodes on demand for the UI on its own D3D11 device, so it can never
   stall capture or encode. Never blocks 1 to 3.
5. UI.

Back-pressure: capture to encode uses `try_send` with capacity equal to the
texture ring size. A full channel drops the frame, counts it, and logs it as a
lost frame. Encode to buffer carries metadata for closed segments only.

### Capture and devices
- One D3D11 device, created on the adapter that drives the captured monitor
  (matched by LUID, overridable in settings), with BGRA and VIDEO_SUPPORT and
  multithread protection. Capture and the FFmpeg D3D11VA device context share it.
- Capture format `Bgra8`, cursor off by default.
- BGRA to NV12 conversion and scaling happen on the GPU (video processor or a
  shader), one pass.
- Encoder choice follows that adapter's vendor: NVIDIA → NVENC, AMD → AMF,
  Intel → QSV. If that fails, try the others through a CPU copy, then the
  software fallback. Log the adapter LUID and the encoder chosen.

### Timestamps and frames
- One clock: QPC ticks. WGC frame timestamps and WASAPI QPC positions are both
  on it.
- Record what Windows delivers, not a resampled stream: every frame WGC hands
  over is encoded once, with its own timestamp (variable frame rate). Never drop
  a frame to hold a rate.
- WGC sends nothing while the picture doesn't change. To keep segments near 2 s,
  if no frame arrives by a segment boundary, re-submit the last texture as a
  keyframe flagged `repeat`. Stepping and frame numbers skip `repeat` frames.
- Frame numbers count from the start of the current buffer and don't change
  when old segments are evicted.
- Settings has a frame-rate cap: off (default), 120, 60, 30. A cap drops frames;
  the settings screen says so next to it.

### Buffer
- MPEG-TS segments: a torn last segment is still readable, there is no init
  segment, and rebuilding the index from disk is simple. One muxer instance per
  segment (not FFmpeg's `segment` muxer), timestamps continuous across segments.
- Segments are about 2 s, cut on video keyframes, a whole number of GOPs. GOPs
  closed, keyframe interval 1 s by default (0.5 to 2 s in settings).
- Every segment carries an audio track from the start, silent until audio
  capture exists. One AAC encoder runs across all segments; audio packets go to
  the segment their PTS falls in. Silence from WASAPI loopback (no packets) is
  filled with synthesised silence on the QPC clock.
- A segment enters the index only after it is fully written and renamed into
  place. Startup recovery deletes partial files and rebuilds the index.
- In-memory index per segment: start and end timestamp, every frame's
  timestamp, frame number and flags (keyframe, repeat), audio packet range.
  Time-to-frame is a lookup, not a division by a frame rate.
- Eviction drops the oldest unpinned segment once total duration exceeds the
  configured length.
- Pinning:
  - Pinned = the in/out selection, or if there is none, the segment under the
    playhead and 30 s either side.
  - Released when the selection is cleared or the review window is hidden.
  - Review holds pins as refcounted leases; only the buffer thread creates and
    deletes files. A segment whose file is still open is deleted later.
  - Setting `max_disk_gb` (default: twice the estimated size of the configured
    length). When it is reached, the oldest pinned segment is evicted and the UI
    shows a notice.

## Features and acceptance criteria

### 1. Configurable buffer
Settings: length (30 s to 30 min), frame-rate cap, quality (constant-quality
presets with a maximum bitrate: NVENC VBR with CQ, QSV ICQ, AMF QVBR; plus a
custom bitrate), keyframe interval, output resolution scale, codec (H.264/HEVC),
buffer folder, `max_disk_gb`, `hotkey_save_seconds`, audio on/off, hotkeys,
capture adapter override.
- Settings persist in a TOML file and are editable in the UI.
- Next to length and quality, show the estimated disk size of the buffer.
- Changing length applies live. Changing quality, codec, scale, keyframe
  interval or frame-rate cap restarts the encoder and starts a new buffer after
  a confirmation that offers "Save current buffer" or "Discard".

### 2. Scrollable timeline
- Horizontal timeline of the whole buffer with a time ruler, zoom (mouse wheel)
  and pan (drag or scrollbar).
- A thumbnail strip: one low-resolution keyframe per segment, generated in the
  background.
- Click or drag moves the playhead. Preview updates during the drag: nearest
  keyframe while dragging, exact frame on release.
- Gaps where nothing was captured (target minimised, lost) show on the timeline.
- Play/pause at 1x with audio. J/K/L shuttle.
- "Live" jumps to the newest frame and follows the live edge while playing; any
  scrub leaves follow mode. Live is up to one segment behind, since only closed
  segments are readable.

### 3. Selection bar for clipping
- Draggable in and out handles on the timeline; `I` and `O` set them at the
  playhead. Selection duration is shown.
- Export writes an MP4 through `rfd`. Two modes:
  - Fast: stream copy, snapped outward to keyframes, so the clip contains the
    whole selection. Show the snapped range before export.
  - Exact: re-encode the first and last GOP with the same encoder and settings,
    in-band parameter sets, copy the rest. If the parameter sets don't match,
    re-encode the whole selection with a progress bar.
- A global hotkey saves the last `hotkey_save_seconds` (default 60) without
  opening the window, always measured back from the live edge, into the clips
  folder with no dialog.
- Clips live in a clips folder (setting). The clip list survives restarts and
  drops files that were deleted outside the app. Clips open in the same viewer.

### 4. Frame stepping
- `,` and `.` step one frame back and forward, in the buffer and in clips.
- Forward step decodes the next frame. Backward step uses a cache of the
  current decoded GOP, at preview resolution. Crossing a GOP boundary decodes
  the previous one; prefetch it in the background when the playhead is in the
  first third of a GOP.
- Cached steps land within 16 ms, GOP-crossing steps within 150 ms, measured
  from keypress to the new frame on screen, logged.
- Show the timestamp, the gap to the previous frame in ms and in 60 Hz frames,
  and the number of frames from the marked start.

### 5. Frame accuracy
- Seeking to frame N decodes forward from the keyframe before it and shows
  exactly frame N, compared by timestamp.
- Stepping visits every non-repeat frame exactly once, in both directions.
- An exact export's first and last frames are the in and out frames shown in
  the viewer. A fast export contains them.
- Test: record `framecounter` for 60 s at 60 fps on a 60 Hz or faster monitor.
  Stepping through the buffer shows every number once, in order, with no gaps or
  repeats. An exact export from frame A to frame B starts at A and ends at B.
- Limit, for the README: capture sees what the compositor shows, at most once
  per monitor refresh. A game rendering faster than the monitor has frames that
  never reach the screen, and nothing records those.

### 6. Capture target lifecycle
- Minimised: nothing is recorded; the timeline shows a gap.
- Resized, DPI or resolution change: recreate the frame pool; letterbox into
  the encode size fixed when the buffer started.
- Window closed: the UI shows "target lost" and recording resumes when a window
  of the same executable appears.

### 7. Window, tray and hotkeys
- Closing the window hides it (`ViewportCommand::Visible(false)`); the app keeps
  recording. Quit is in the tray menu.
- Only the save hotkey is global. `I`, `O`, `,`, `.` and J/K/L work only with the
  window focused. A failed global hotkey registration is shown in the UI.
- Hotkey and tray events go straight to the buffer thread, not through egui's
  `update()`, so they work while the window is hidden.

## UI looks
The UI follows SELF, hazylua's design system (hazylua/designs, `systems/self`).
The looks and the specs must match SELF; it doesn't have to be a 1:1 copy, and
the Rust side can have its own character.
- SELF's Rust implementation lives in `self-egui/`, separate from the app, so it
  can later move to `systems/self/impl/` in the designs repo without changes:
  - `self-egui/` is a library crate that depends only on egui. It never imports
    anything from rewind; rewind uses it like any outside crate.
  - `self-egui/gen` is a small binary that takes the path to a designs checkout's
    `systems/self` folder, reads SELF's token files there and writes
    `self-egui/src/tokens.rs` (colors for light and dark, spacing, radii, type
    sizes, durations, both densities). The generated file is committed.
  - Fonts, the generated tokens, the widgets, a README and a
    `DESIGN_SYSTEM_VERSION` file (the SELF version used) all sit inside
    `self-egui/`. Apply each SELF release's changelog when updating.
  - App-specific widgets (timeline, playhead, handles, preview) stay in rewind,
    built from `self-egui`'s tokens and widgets.
  - License: `self-egui/` carries its own copy of the root `LICENSE` and the
    same README license section, so it keeps its terms when it moves.
- Fonts: IBM Plex Sans for text, Lilex for timecodes and frame numbers, bundled
  as TTF (egui doesn't read WOFF2).
- Components (button, segmented, slider, switch, checkbox, radio, field, menu,
  dialog, popover, notice, statusarea, tabs, table, chip, meter, empty state)
  are egui widgets drawn from SELF's component specs. Layout follows SELF's
  workbench frame (sidebar: Buffer, Clips, Settings), preferences pattern for
  settings, confirmation pattern for the restart prompt, list-detail for clips.
- Dotted edges, hatches and glow are custom-painted. Known gaps, accepted: no
  backdrop blur (the Room uses SELF's opaque `color-room` fill), egui's own text
  baseline placement, no OpenType tabular figures (use Lilex for figures that
  must line up).
- SELF has no scrubber. The timeline, playhead, handles and preview are drawn
  with SELF tokens.

## Performance budget
rewind runs beside games and other heavy apps, so it must not hog resources.
These are targets on whatever machine it runs on, measured against the same
machine without rewind:
- While recording 1440p60 with the window hidden, process CPU stays under about
  3% of all cores, averaged over 5 minutes.
- The game's frame times don't change: PresentMon p99 within 1 ms of a run
  without rewind.
- Zero lost frames in the log, where "lost" means a frame dropped for a full
  channel or a late encoder, counted separately.
- Captured frames reach the encoder as D3D11 textures with no CPU copy (from
  milestone 8). The review preview may copy to CPU.
- Steps and the 16 / 150 ms timings are measured on the same machine.

## Code rules
- Unit tests in `rewind-core` for the ring index, eviction, pinning, the disk cap,
  time-to-frame mapping with variable frame durations, keyframe snapping and
  audio packet assignment at segment boundaries. They run without a GPU,
  FFmpeg or Windows.
- No stubs or TODO placeholders in a milestone you call done.
- Errors reach the UI as readable messages; details go to a log file.
- Comments explain why, not what. Commit messages name the concrete change.

## Milestones
Stop after each one, tell me exactly how to test it by hand, and wait for my
go-ahead. The config struct and TOML loading exist from milestone 1; only the
settings UI waits for milestone 6.
1. FFmpeg build setup and `framecounter`. Capture a chosen window to a single
   MP4: shared device on the capture adapter, texture ring, variable frame rate
   timestamps, CPU hand-off into the encoder. Plus a test binary that pushes
   captured frames zero-copy into the matching hardware encoder for 10 s, to
   prove the device sharing before anything is built on it.
2. Segment ring (video plus a silent audio track), per-frame index, eviction,
   pinning, disk cap, the save-last-N-seconds hotkey, hidden window.
3. `self-egui` (tokens, fonts and the widgets this milestone uses) and the egui window in SELF's looks: timeline, thumbnails, playhead, live, playback
   of the buffer (silent).
4. Frame stepping with the GOP cache, frame-accurate seeking, the
   `framecounter` acceptance test.
5. In/out selection, fast export, clip list.
6. Settings UI.
7. Audio capture, sync and playback. A/V offset at both ends of an export
   under one video frame, checked with a clap-and-flash test.
8. Zero-copy D3D11 path into the hardware encoder with encoder fallback; the
   performance budget measured.
9. Exact-cut export, tray icon, startup recovery of an existing buffer.

## Before writing code
Reply with:
- the crate versions you plan to use, with `cargo tree -d` clean for `windows`;
- the module layout;
- the FFmpeg build you'll pin (exact file and version) and whether it has the
  Media Foundation encoders;
- whether `windows-capture` can use our device, or the plan to call WGC directly;
- the timestamp model, from WGC and WASAPI to segment PTS;
- the pin, eviction and disk-cap rules as a state machine;
- a test plan that maps each acceptance criterion to how it will be checked;
- any part of this prompt you think is wrong or risky, and your open questions.
Then wait for my reply.
