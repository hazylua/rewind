# Using rewind

Everything rewind does, in detail. For what it is and where to get it, see the [README](../README.md). To build it, see [Building rewind](building.md).

## Install and update

Each [release](https://github.com/hazylua/rewind/releases) has two downloads.

**`rewind-…-installer.exe`** installs rewind for your user without asking for an administrator, adds it to the Start menu, and can let it start with Windows. Uninstalling asks whether to delete the buffer and the settings too, and keeps your clips.

**`rewind-…-portable.zip`** runs without installing: unpack it and start `rewindw.exe`. Settings, buffer and logs are in its own `data` folder, because of the file `portable.txt` beside the program. Clips go to `Videos\rewind`, as with the installed one.

rewind looks for a newer release on GitHub when it starts and once a day, and shows it in the sidebar. Updating downloads its installer, checks it against the SHA-256 that GitHub has for it, replaces the program where it is, portable or installed, and opens it again. The buffer stays, and recording goes on if the game is still open. The check sends nothing but a request to GitHub, and **Settings > Updates** turns it off. You can also run a newer installer yourself, or unpack a newer zip and move `data` into it.

rewind isn't signed, so Windows may say that it protected your PC. **More info** and then **Run anyway** starts it.

## Keep the last minutes of a game

Open rewind from the Start menu, or `rewindw.exe` in the folder from the zip. Choose the game from the list of open windows, and recording starts. The one you chose last is at the top. **Stop recording** ends it and keeps the buffer, so you can still go through it, export from it and save clips. **Start recording** leads back to the list. Choosing the same program goes on with the buffer. Choosing another one deletes it, and rewind asks first whether to save it as a clip.

rewind can also start recording by itself. Tick **Auto-record** beside a program's title while you record it, or tick any of the open programs under Auto-record in the settings. Recording starts once a ticked program has been open for five seconds. If you stop it, it starts again the next time the program opens. While another program is being recorded, nothing changes. Otherwise the new recording replaces the buffer of another program without asking. The list is in `auto-record.txt` in the data folder.

With a program ticked, closing the window leaves rewind waiting as an icon beside the clock. It can start with Windows too: turn that on under Start in the settings. It then waits without a window. If you open the window while it waits, you can also choose there. Starting rewind again brings up the window of the one that is running.

The window's title can also be given in the terminal, for example to record without choosing. `rewind.exe` is beside `rewindw.exe`:

```powershell
rewind list
rewind run --window "part of the title"
```

This records the window into a buffer of short files in `%LOCALAPPDATA%\rewind\buffer`, or `data\buffer` in the portable version, and deletes the oldest as new ones arrive. The game's sound is recorded with it. A window shows the buffer. To stop recording, use its **Stop recording** button or the menu of the icon beside the clock. That menu also quits rewind, as does Enter in the terminal.

- **Ctrl+Alt+F10** saves the last 60 seconds as an MP4 in `Videos\rewind`, also while the game has the focus. The clip starts at the keyframe before that, so it can be up to a second longer.
- While the window is minimised, nothing is recorded. If it closes, recording goes on when the same program opens a window again.
- Starting again goes on with the buffer that is there, also after a crash. The timeline shows a short gap in between, however long it was, and labels where each recording started with the date and time. If the last recording was of another program, or its format was different, its buffer is deleted. Saved clips stay.
- The buffer takes at most twice its estimated size on disk: about 2.3 GB for five minutes of 1080p at 60 frames per second and high quality, and 5.4 GB at 144.

In the window:

- Click or drag on the timeline to go to a moment. Dragging shows the nearest keyframe, letting go the exact frame.
- The timeline shows the last seconds up close, and the bar above it is the whole buffer. While the picture is live, the timeline follows the newest frames. It holds still as soon as you scroll, click or pause. **Live** goes back to the newest.
- Scroll with the mouse wheel, by dragging the bar, by dragging the timeline with the right or middle button, or with the left and right arrow keys. Ctrl and the wheel zoom, as do + and -.
- Shift with an arrow key moves the picture by a second. Home goes to the oldest frame, and End to the newest.
- Space plays and pauses. L plays forwards and J backwards, each press doubling the speed up to 8x. K pauses. Above 2x only keyframes are shown.
- `,` and `.` step one frame back and forward. Frames that only repeat the picture before them are skipped. Next to the frame's time is how long after the frame before it appeared, and once a start is marked, how many frames it is from there.
- I marks the first frame of a clip and O the last. The handles on the timeline move them. **Export** saves that part as an MP4 with the name you choose. **Fast** copies it without encoding it again. Such a copy can only start and end at keyframes, so next to the button is the range the file will have. It always contains everything you marked. **Exact** saves exactly the frames you marked, and encodes the ones before the first keyframe again.
- **Live** follows the newest frames, about two to four seconds behind the game.
- **Clips** lists the MP4 files in the clips folder, also those from before. They are grouped by the program they were recorded from. rewind notes its title in the clip, so a renamed clip stays in its group. Older clips are grouped by their file name, and the ones it can't place are under **Other**. With more than one group, each shows four and a half clips and scrolls for the rest. Choose one to play it and step through it with the same keys. Point at a clip to see its bin icon, which moves it to the Recycle Bin, where it still takes disk space until you empty it. Windows asks first if the drive has no Recycle Bin. Right-click a clip to open it in your default player or another app, or to copy the video or its path. A copied video pastes as a file, for example into a chat or a folder. A paused clip can also be renamed, moved or deleted in Explorer while it's open.
- The upload icon at the top sends the clip that is open to your channel, with the title, visibility and playlist you choose. rewind remembers the visibility and playlist for the next upload. The first time, press **Sign in** and allow it in your browser. By signing in you agree to rewind's [terms](https://hazylua.dev/rewind/terms/) and [privacy policy](https://hazylua.dev/rewind/privacy/), and to [YouTube's terms](https://www.youtube.com/t/terms). You can close the dialog and go on while it uploads: the sidebar shows how far it is, and leads back to the dialog. If the connection breaks off, the upload goes on where it stopped. Quitting rewind cancels it. A clip that is already on your channel has a YouTube icon at the end of its row, which opens its page. It can't be uploaded again. rewind asks YouTube for the sizes of your newest 1,000 videos and compares them with the clips, so this also works after a new install, once you have signed in. It misses a clip that was changed after the upload. **Settings > YouTube** links to all three and signs out. The icon is only there in a build that has a [Google client](building.md#youtube).
- What you are looking at, and 30 seconds on either side, isn't deleted until you move on, switch to the clips or minimise the window. If a part is marked, that part is kept instead.
- Closing the window hides it, and recording goes on. Click the icon beside the clock to open it again. Its menu can also save a clip or stop recording. Windows may keep the icon behind the arrow there. Hidden or minimised, rewind uses about as little as recording alone. Playing 1080p at 144 frames per second takes about one and a half CPU cores.

`--no-window` records without the window.

These settings are for the buffer: `buffer_seconds`, `hotkey_save_seconds`, `save_hotkey`, `buffer_folder`, `clips_folder` and `max_disk_gb`. See below for the settings file.

## Settings

Settings in the sidebar changes everything in the settings file, and shows how much disk space the buffer takes at most. The length, the disk limit, the clips folder and the hotkey apply without stopping. The other settings start a new buffer, and rewind asks first whether to save the current one as a clip. Applying rewrites the settings file, without the comments that were in it.

## Game capture

By default rewind records the window as Windows shows it, which is at most one frame per refresh of the monitor. With Capture set to Game, it records each frame that the game presents, with the time it was presented. On Windows 10 there is also no yellow border.

**This loads a file, `rewind_game_hook.dll`, into the game. Anti-cheat software can block that or ban your account.** rewind doesn't hide the file. It asks before the first use and remembers the answer. In the settings file that is `capture_method = "game"` together with `game_capture_accepted = true`. Without the second line, rewind records the window.

It works with 64-bit games that use Direct3D 11 or 12, without HDR. For others, rewind records the window and says why. The pointer isn't recorded.

## Record a window to one file

```powershell
rewind record --window "part of the title" --seconds 60 --out clip.mp4
```

Settings come from `%APPDATA%\rewind\config.toml`, or the file given with `--config`. Without a file, the defaults in [settings.rs](../rewind-core/src/settings.rs) apply. Both ways of recording use `codec`, `quality`, `custom_bitrate_mbps`, `keyframe_interval_ms`, `output_scale`, `frame_rate_cap`, `capture_cursor` and `capture_adapter`. Logs go to `%LOCALAPPDATA%\rewind\logs`. The portable version has both in its `data` folder.

## Limits

- Windows 10 2004 (build 19041) or later, x64. Games must run windowed or borderless.
- Window capture sees what the desktop compositor shows, at most once per monitor refresh. A game rendering faster than the monitor has frames that never reach the screen, and only game capture records those.
- Windows doesn't say which Direct3D 12 queue presents. If a game uses several and presents from a thread that draws nothing, game capture could choose the wrong one and record unfinished frames.
- When a game makes a new swap chain, for example after a change of its display settings, game capture can lose up to half a second.
- The sound is the game's own. If Windows can't record it alone, rewind records the sound of all programs and says so in the window. Then what you play back in rewind is recorded too.
- Playing at normal speed has sound. The live view is silent, because you hear the game itself. Clips from other programs only have sound if it's 48 kHz stereo.
- `rewind record` has no sound.
