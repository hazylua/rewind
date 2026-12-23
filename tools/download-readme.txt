rewind: a lightweight replay buffer for Windows
https://github.com/hazylua/rewind

It keeps the last minutes of a game, so that you can step through a moment frame by
frame and save it as a clip.

START
  1. Portable: unpack the whole folder. The program needs the .dll files beside it, and
     keeps its settings and buffer in the data folder there.
  2. Open the game, windowed or borderless.
  3. Start rewind from the Start menu, or double-click rewindw.exe, and choose the game.

  Windows may warn that it doesn't know the program, because it isn't signed. "More
  info" and then "Run anyway" starts it.

  Ctrl+Alt+F10 saves the last 60 seconds in Videos\rewind. Closing the window hides
  it. The icon beside the clock opens it again, and its menu stops rewind.

  rewind.exe is the same program for a terminal.

NEEDS
  Windows 10 2004 or later, 64-bit. A graphics card from AMD, NVIDIA or Intel is best.
  Without one the processor encodes the video, which can slow the game down.

LICENSE
  Free for noncommercial purposes, see LICENSE.txt. What rewind is built from has
  licenses of its own, in the licenses folder.

  The av*.dll and sw*.dll files are FFmpeg, under the LGPL version 3. You may replace
  them with your own build of the same version. They are unchanged from
  https://github.com/BtbN/FFmpeg-Builds, release autobuild-2026-11-30-12-45, and the
  source is https://github.com/FFmpeg/FFmpeg/commit/945159fc5b
