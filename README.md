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

**A mockingbird sings back what it just heard. rewind does that with your game.**

It keeps the last few minutes while you play. Press a key to save them as a clip,
or scroll back and look at any moment, frame by frame.

### [Download for Windows](https://github.com/hazylua/rewind/releases/latest)

Free. No ads, no account, no watermark.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/rewind-dark.webp">
  <img src="docs/images/rewind-light.webp" width="920" alt="rewind's window: a kart race paused on one frame, a timeline of small pictures below it, and a marked part ready to export">
</picture>

</div>

## How it works

1. **Pick your game** from the list of open windows, and rewind starts recording.
2. **Play.** The last five minutes are always there, or up to 30 if you like.
3. **Press Ctrl+Alt+F10** to save the last minute without leaving the game.

Tick **Auto-record** and you can skip the first step: rewind starts whenever that game opens.

## See exactly what happened

Pause, then step through the game one frame at a time with `.` and `,`. Mark a start and an end, and export that part as an MP4.

<img src="docs/images/stepping.webp" width="920" alt="Stepping through the race one frame at a time, then marking a start and an end">

rewind shows how many milliseconds passed between two frames, and how many frames it is from the start you marked. Handy when a combo drops and you want to know by how much.

## From the game to YouTube

Pick a clip, press the upload icon, and it goes to your channel with the title, visibility and playlist you choose.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/clips-dark.webp">
  <img src="docs/images/clips-light.webp" width="920" alt="rewind's list of clips, two of them with a YouTube icon, beside the clip that is open">
</picture>

- Keep playing while it uploads. If your connection drops, the upload goes on where it stopped.
- Clips that are already on your channel have a YouTube icon, which opens the video.

<sub>In testing: for now, only invited Google accounts can sign in.</sub>

## What it has over the others

Most clip recorders come with ads, a login or a page of encoder settings. rewind is one window with your game in it.

| | rewind | Medal | Outplayed | NVIDIA App | OBS Studio |
|---|:---:|:---:|:---:|:---:|:---:|
| No ads | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed] | ✅ | ✅ |
| No watermark | ✅ | ❌ [unless you pay][medal] | ❌ [unless you pay][outplayed-faq] | ✅ | ✅ |
| Above 60 fps for free | ✅ | ❌ [unless you pay][medal] | – | ✅ | ✅ |
| Works without a GeForce card | ✅ | ✅ | ✅ | ❌ [GeForce only][nvidia] | ✅ |
| Runs on its own | ✅ | ✅ | ❌ [needs Overwolf][outplayed] | ✅ | ✅ |
| No sign-up or setup guide | ✅ | ❌ [account first][medal-account] | ✅ | ✅ | ❌ [setup first][obs] |

<sub>Free versions, checked in December 2026. A dash means its pages don't say.</sub>

## And the rest

- **A window worth looking at.** Your game, a timeline, and the keys that move it. Light and dark, following Windows.
- **Your game stays fast.** Beside Path of Exile 2 at 1080p and 144 Hz, rewind used about 1% of the processor, and the typical frame took as long as without it ([measurements](docs/PLAN.md#milestone-8-decisions)).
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

<sub>The pictures show [SuperTuxKart](https://supertuxkart.net) on Cocoa Temple, a track by Jean-Manuel Clémençon. The track is under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), and so are these pictures.</sub>

[medal]: https://support.medal.tv/support/solutions/articles/48001218475-medal-premium-faq
[medal-account]: https://support.medal.tv/support/solutions/articles/48001147502-what-is-medal-and-how-to-create-an-account
[outplayed]: https://www.overwolf.com/app/overwolf-outplayed
[outplayed-faq]: https://support.overwolf.com/de/support/solutions/articles/9000233902-outplayed-subscription-faq
[nvidia]: https://forgepc.co.uk/versus/steam-game-recording-vs-nvidia-app
[obs]: https://github.com/StuckInLimbo/OBS-ReplayBuffer-Setup
