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

It keeps the last few minutes while you play. Press a key to save them as a clip,
or scroll back and look at any moment, frame by frame.

### [Download for Windows](https://github.com/hazylua/rewind/releases/latest)

Free. No ads, no account, no watermark.

<img src="docs/images/buffer.webp" width="920" alt="rewind's window: Path of Exile 2 paused on one frame, 27 seconds back, with a timeline of small pictures below it">

</div>

## Why I made it

Steam's replay buffer is lovely. It's always there, and when something happens you just go back and grab it. I wanted that for every game, without Steam around it, and with more control over what I do with the recording.

So rewind is its own small program. I use it to look back at my matches in competitive games, and to keep the good moments from everything else I play.

- **Review yourself while it's fresh.** Go back to the punish you dropped in a fighting game, or the teamfight that went wrong in a MOBA, and see what really happened, one frame at a time.
- **Keep the moment.** Press a key to save it, then send it to YouTube from the same window.

## How it works

1. **Pick your game** from the list of open windows, and rewind starts recording.
2. **Play.** The last five minutes are always there, or up to 30 if you like.
3. **Press Ctrl+Alt+F10** to save the last minute without leaving the game.

Tick **Auto-record** and you can skip the first step: rewind starts whenever that game opens.

## See exactly what happened

Pause, then step through the game one frame at a time with `.` and `,`. Mark a start and an end, and export that part as an MP4.

<img src="docs/images/stepping.webp" width="920" alt="The buttons and keys for moving through the game: play, previous frame, next frame, live, mark start and mark end">

rewind shows how many milliseconds passed between two frames, and how many frames it is from the start you marked. Handy when a combo drops and you want to know by how much.

## From the game to YouTube

Pick a clip, press the upload icon, and it goes to your channel with the title, visibility and playlist you choose.

<img src="docs/images/clips.webp" width="920" alt="Three Path of Exile 2 clips in rewind, two of them with a YouTube icon, beside the clip that is open">

- Keep playing while it uploads. If your connection drops, the upload goes on where it stopped.
- Clips that are already on your channel have a YouTube icon, which opens the video.

<sub>In testing: for now, only invited Google accounts can sign in.</sub>

## Beside the others

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/compare-dark-narrow.webp">
  <source media="(max-width: 600px)" srcset="docs/images/compare-light-narrow.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-dark.webp">
  <img src="docs/images/compare-light.webp" width="920" alt="rewind has everything on the list: no ads, no watermark, games from any store, no other app, no GeForce card needed, no account or setup guide, above 60 fps for free, and YouTube uploads, which are in testing. Steam, Medal, Outplayed, the NVIDIA App and OBS Studio each miss at least one. The table below has the details.">
</picture>

<details>
<summary>The same as text, with sources</summary>

| | rewind | Steam | Medal | Outplayed | NVIDIA App | OBS Studio |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| No ads | ✅ | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed] | ✅ | ✅ |
| No watermark | ✅ | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed-faq] | ✅ | ✅ |
| Games from any store | ✅ | ❌ [only through Steam][steam] | ✅ | ✅ | ✅ | ✅ |
| Needs no other app | ✅ | ❌ [needs Steam][steam] | ✅ | ❌ [needs Overwolf][outplayed] | ✅ | ✅ |
| Works without a GeForce card | ✅ | ✅ | ✅ | ✅ | ❌ [GeForce only][nvidia] | ✅ |
| No account or setup guide | ✅ | ❌ [Steam account][steam] | ❌ [account first][medal-account] | ✅ | ✅ | ❌ [setup first][obs] |
| Above 60 fps for free | ✅ | – | ❌ [unless you pay][medal] | – | ✅ | ✅ |
| Uploads to YouTube | ✅ in testing | ❌ [save it, then upload][steam-share] | – | ✅ [yes][outplayed-share] | ❌ [removed][nvidia-share] | – |

</details>

<sub>Free versions, checked in December 2026. A dash means I couldn't find out.</sub>

## Your game stays fast

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/measure-dark-narrow.webp">
  <source media="(max-width: 600px)" srcset="docs/images/measure-light-narrow.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/measure-dark.webp">
  <img src="docs/images/measure-light.webp" width="920" alt="1% of the processor. 8.9 ms per frame with or without rewind; the slowest 1% took 17.8 ms with it and 19.4 ms without. 0 frames lost out of 54,004 in three minutes at 300 fps. Measured at 1080p on a Radeon RX 7700 XT.">
</picture>

The slowest frames came out faster with rewind. I don't know why, so don't count on that part. [All the measurements](docs/PLAN.md#milestone-8-decisions) are in the plan.

## And the rest

- **A window worth looking at.** Your game, a timeline, and the keys that move it. Light and dark, following Windows.
- **Clips that are yours.** They're plain MP4 files in a folder on your PC, and rewind lists them by game. Nothing is uploaded unless you upload it. rewind only asks GitHub for updates, which you can turn off.
- **Only the game's sound.** Your music and your calls stay out of the clip. If Windows can't keep them apart, rewind says so.

## Before you install

- You need Windows 10 (version 2004) or 11, 64-bit, and a game that runs windowed or borderless.
- rewind isn't signed yet, so Windows may say that it protected your PC. **More info**, then **Run anyway** starts it.
- There's an installer and a portable zip. Both update themselves when you say so.

More: [using rewind](docs/manual.md) · [building it](docs/building.md)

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
