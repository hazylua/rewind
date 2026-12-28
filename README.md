<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="rewind/assets/icon/tray-white.svg">
  <img src="rewind/assets/icon/tray-black.svg" width="128" alt="A singing mockingbird">
</picture>

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/wordmark-dark.svg">
    <img src="docs/images/wordmark-light.svg" height="44" alt="rewind">
  </picture>
</h1>

*A little mockingbird sat down to watch you play, and now it won't stop singing about it.*

rewind is a replay buffer for Windows. It records the game you're playing into a rolling buffer,
so you can save the last minute as a clip, or go back through it frame by frame.

### [Download for Windows](https://github.com/hazylua/rewind/releases/latest)

Windows 10 or 11, 64-bit. Free for noncommercial use.

<img src="docs/images/buffer.webp" width="920" alt="rewind's window: Path of Exile 2 paused on one frame, 27 seconds back, with a timeline of small pictures below it">

</div>

## Why I made it

Steam's replay buffer is great and really convenient, but I always feel like little things are missing, like going back frame by frame, or clips just being normal files without having to export each one from Steam. And of course it's bound to Steam. Having to add a non-Steam game every time I want to record one is really kind of annoying.

So I looked around for something with the same features: a buffer you can scroll, nudging forward and back, saving clips, easy to use. Most of what I found was either AI slop or, like Medal, wanted money for basic stuff like recording above 1080p and 60 fps, or getting rid of the watermark. OBS is kind of obnoxious to set up when you're not a streamer. Getting it to start with the PC, setting up the buffer and saving it just isn't fun. The AMD and NVIDIA ones only work with their own cards, and in my experience they're sometimes just bad.

In my head, something so simple should have been made a long time ago. So I made it: intuitive, easy to use, easy to share from, and especially fast, without hogging your resources. It does one thing, does it really well, and doesn't get in your way. That's the whole point.

I use it for two things:

- **Reviewing my own matches.** If I drop a punish in a fighting game or a teamfight goes wrong in a MOBA, I can go back right away and step through it.
- **Saving clips.** One hotkey while the game is running.

## How it works

1. Pick the game from the list of open windows. Recording starts right away.
2. Play. rewind keeps the last 5 minutes on disk and deletes the oldest part as new footage comes in. You can set it to up to 30 minutes.
3. Press **Ctrl+Alt+F10** to save the last 60 seconds as an MP4. It works while the game has the focus.

If you tick **Auto-record** for a game, recording starts by itself whenever that game opens.

## Going frame by frame

Pause and use `,` and `.` to step one frame back or forward. `I` and `O` mark the start and end of a clip, and **Export** saves that part as an MP4.

<img src="docs/images/stepping.webp" width="920" alt="The buttons and keys for moving through the game: play, previous frame, next frame, live, mark start and mark end">

Next to the time, rewind shows how many milliseconds passed since the previous frame, and how many frames you are from the start you marked. So if you drop a combo, you can count by how many frames.

There are two ways to export. **Fast** copies the video without encoding it again, but can only cut at keyframes, so you may get a little extra on each side. **Exact** cuts on the frames you marked.

## Planned: YouTube uploads

> [!NOTE]
> This isn't open to everyone yet. For now it only works for Google accounts I've invited.

Open a clip, press the upload icon, and pick a title, visibility and playlist. rewind sends it straight to your channel.

<img src="docs/images/clips.webp" width="920" alt="Three Path of Exile 2 clips in rewind, two of them with a YouTube icon, beside the clip that is open">

- Uploads run in the background. If your connection drops, they continue where they stopped.
- Clips that are already on your channel get a YouTube icon that opens the video.

The [privacy policy](site/privacy.md) says what rewind reads from your account, and the [terms of service](site/terms.md) cover the rest.

## Compared to other recorders

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/compare-dark-narrow.webp">
  <source media="(max-width: 600px)" srcset="docs/images/compare-light-narrow.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-dark.webp">
  <img src="docs/images/compare-light.webp" width="920" alt="rewind has no ads and no watermark, records games from any store, needs no other app, GeForce card, account or setup guide, and goes above 60 fps for free. YouTube uploads are planned. Steam, Medal, Outplayed, the NVIDIA App and OBS Studio each miss at least one. The table below has the details.">
</picture>

<details>
<summary>The same as text, with sources</summary>

| | rewind | Steam | Medal | Outplayed | NVIDIA App | OBS Studio |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| No ads | ✅ | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed] | ✅ | ✅ |
| No watermark | ✅ | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed-faq] | ✅ | ✅ |
| Games from any store | ✅ | ❌ [Steam only][steam] | ✅ | ✅ | ✅ | ✅ |
| Needs no other app | ✅ | ❌ [needs Steam][steam] | ✅ | ❌ [needs Overwolf][outplayed] | ✅ | ✅ |
| No GeForce card needed | ✅ | ✅ | ✅ | ✅ | ❌ [GeForce only][nvidia] | ✅ |
| No account or setup guide | ✅ | ❌ [Steam account][steam] | ❌ [account first][medal-account] | ✅ | ✅ | ❌ [setup first][obs] |
| Above 60 fps for free | ✅ | – | ❌ [unless you pay][medal] | – | ✅ | ✅ |
| Uploads to YouTube | planned | ❌ [by hand][steam-share] | – | ✅ [yes][outplayed-share] | ❌ [removed][nvidia-share] | – |

</details>

<sub>Free versions, checked in December 2026. A dash means I couldn't find out.</sub>

## Good to know

- Clips are plain MP4 files in `Videos\rewind`, grouped by game in the app.
- Only the game's sound is recorded, so music and calls stay out. If Windows can't separate them, rewind records everything and tells you.
- Five minutes of 1080p at 60 fps takes at most about 2.3 GB on disk.
- rewind goes online to check GitHub for updates, which you can turn off, and for YouTube if you use it.
- It follows Windows' light or dark mode.

## Installing

- You need Windows 10 (version 2004 or later) or Windows 11, 64-bit. Games have to run windowed or borderless.
- There's an installer and a portable zip. Both can update themselves.
- rewind isn't signed yet, so Windows may show a "Windows protected your PC" warning. Click **More info**, then **Run anyway**.

More: [using rewind](docs/manual.md) · [building it](docs/building.md) · [privacy policy](site/privacy.md) · [terms of service](site/terms.md)

## License

Anyone may use, change and share this for free for noncommercial purposes. Selling it or using it commercially is not allowed. The terms are [PolyForm Noncommercial 1.0.0](LICENSE).

Companies can ask for a commercial license at [hazylua@proton.me](mailto:hazylua@proton.me).

<sub>The game in the pictures is Path of Exile 2, by Grinding Gear Games, which has nothing to do with rewind.</sub>

[medal]: https://support.medal.tv/support/solutions/articles/48001218475-medal-premium-faq
[medal-account]: https://support.medal.tv/support/solutions/articles/48001147502-what-is-medal-and-how-to-create-an-account
[outplayed]: https://www.overwolf.com/app/overwolf-outplayed
[outplayed-faq]: https://support.overwolf.com/de/support/solutions/articles/9000233902-outplayed-subscription-faq
[nvidia]: https://www.nvidia.com/en-eu/software/nvidia-app/system-requirements/
[nvidia-share]: https://www.itechguides.com/nvidia-app-has-replaced-geforce-experience-what-changed-whats-missing-and-whether-you-need-it/
[steam]: https://www.pcgamer.com/games/steams-background-recording-feature-is-the-new-gold-standard-of-game-clipping/
[steam-share]: https://maketecheasier.com/review-gameplay-with-steam-game-recording
[outplayed-share]: https://support.overwolf.com/support/solutions/articles/9000265168-outplayed-sharing-clips-faq
[obs]: https://github.com/StuckInLimbo/OBS-ReplayBuffer-Setup
