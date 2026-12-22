# self-egui

SELF, hazylua's design system, for [egui](https://github.com/emilk/egui). It depends only on egui and knows nothing about the app that uses it.

```rust
self_egui::theme::install(&ctx, Labels { close: "Close" }); // once, at the start

use self_egui::theme::Labels;
use self_egui::widgets::{Button, Variant};
if ui.add(Button::new(Variant::Primary, "Save")).clicked() { /* … */ }
```

- `tokens` has SELF's colors for light and dark, its sizes for both densities, and its durations.
- `theme` loads the fonts, keeps the few words the widgets show themselves, and sets egui's own styles. egui follows the system's choice of light or dark.
- `widgets` has the workbench frame (`header`, `sidebar`, `main_area`, `footer`), `Button`, `NavItem`, `dialog`, `dot`, `notice`, `work_area` and what forms need: `fieldset`, `field`, `text_input`, `segmented` and `checkbox`. More are added when an app needs them.

## Update to a new SELF version

```powershell
cargo run -p self-egui-gen -- path\to\designs\systems\self
```

This writes `src/tokens.rs` and `DESIGN_SYSTEM_VERSION` from SELF's token files. Changes to components are in SELF's changelog and have to be applied to the widgets by hand.

## Differences from SELF

- The Room (header, sidebar and footer) is opaque. egui can't blur what is behind it.
- The wordmark is set in IBM Plex Sans, not in Ubuntu 500, which isn't bundled.
- egui places text by its own baseline rules.

## License

Anyone may use, change and share this for free for noncommercial purposes. Selling it or using it commercially is not allowed. The terms are [PolyForm Noncommercial 1.0.0](LICENSE).

Companies can ask for a commercial license at [hazylua@proton.me](mailto:hazylua@proton.me).

The fonts have their own license, the SIL Open Font License 1.1: [IBM Plex Sans 3.006](fonts/ibm-plex-sans/OFL.txt) and [Lilex 2.630](fonts/lilex/OFL.txt).
