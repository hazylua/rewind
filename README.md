# rewind

A lightweight replay buffer for Windows. It keeps the last few minutes of a game in a rolling buffer, so a moment can be reviewed frame by frame on a second monitor and exported as a clip.

It's in development. The specification is in [docs/PROMPT.md](docs/PROMPT.md) and the technical plan in [docs/PLAN.md](docs/PLAN.md).

## Limits

- Windows 10 2004 (build 19041) or later, x64. Games must run windowed or borderless.
- Capture sees what the desktop compositor shows, at most once per monitor refresh. A game rendering faster than the monitor has frames that never reach the screen, and nothing records those.

## License

Anyone may use, change and share this for free for noncommercial purposes. Selling it or using it commercially is not allowed. The terms are [PolyForm Noncommercial 1.0.0](LICENSE).

Companies can ask for a commercial license at [hazylua@proton.me](mailto:hazylua@proton.me).
