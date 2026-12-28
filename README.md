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

Steam's replay buffer is great and really convenient, but I always feel like little things are missing, like going back frame by frame, or saving outside of Steam itself. And of course it's bound to Steam. Having to add a non-Steam game every time I want to record one is really kind of annoying.

So I looked around for something with the same features: a buffer you can scroll, nudging forward and back, saving clips, easy to use. Most of what I found was either AI slop or, like Medal, had features locked behind a payment. OBS is kind of obnoxious to set up when you're not a streamer. Getting it to start with the PC, setting up the buffer and saving it just isn't fun. The AMD and NVIDIA ones only work with their own cards, and in my experience they're sometimes just bad.

In my head, something so simple should have been made a long time ago. So I made it: intuitive, easy to use, easy to share from, and especially fast, without hogging your resources.

I use it for two things:

- **Review yourself while it's fresh.** Go back to the punish you dropped in a fighting game, or the teamfight that went wrong in a MOBA, and see what really happened, one frame at a time.
- **Keep the moment.** Press a key and it's saved. Sending it to YouTube from the same window is planned.

## How it works

1. **Pick your game** from the list of open windows, and rewind starts recording.
2. **Play.** The last five minutes are always there, or up to 30 if you like.
3. **Press Ctrl+Alt+F10** to save the last minute without leaving the game.

Tick **Auto-record** and you can skip the first step: rewind starts whenever that game opens.

## See exactly what happened

Pause, then step through the game one frame at a time with `.` and `,`. Mark a start and an end, and export that part as an MP4.

<img src="docs/images/stepping.webp" width="920" alt="The buttons and keys for moving through the game: play, previous frame, next frame, live, mark start and mark end">

rewind shows how many milliseconds passed between two frames, and how many frames it is from the start you marked. Handy when a combo drops and you want to know by how much.

## Planned: from the game to YouTube

> [!NOTE]
> **Planned.** Uploads aren't open to everyone yet. They work for a few invited Google accounts.

You'll pick a clip, press the upload icon, and it goes to your channel with the title, visibility and playlist you choose.

<img src="docs/images/clips.webp" width="920" alt="Three Path of Exile 2 clips in rewind, two of them with a YouTube icon, beside the clip that is open">

- Keep playing while it uploads. If your connection drops, the upload goes on where it stopped.
- Clips that are already on your channel have a YouTube icon, which opens the video.

## Beside the others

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
| Games from any store | ✅ | ❌ [only through Steam][steam] | ✅ | ✅ | ✅ | ✅ |
| Needs no other app | ✅ | ❌ [needs Steam][steam] | ✅ | ❌ [needs Overwolf][outplayed] | ✅ | ✅ |
| Works without a GeForce card | ✅ | ✅ | ✅ | ✅ | ❌ [GeForce only][nvidia] | ✅ |
| No account or setup guide | ✅ | ❌ [Steam account][steam] | ❌ [account first][medal-account] | ✅ | ✅ | ❌ [setup first][obs] |
| Above 60 fps for free | ✅ | – | ❌ [unless you pay][medal] | – | ✅ | ✅ |
| Uploads to YouTube | planned | ❌ [save it, then upload][steam-share] | – | ✅ [yes][outplayed-share] | ❌ [removed][nvidia-share] | – |

</details>

<sub>Free versions, checked in December 2026. A dash means I couldn't find out.</sub>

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
