# self-egui

SELF, hazylua's design system, for [egui](https://github.com/emilk/egui). It depends only on egui and knows nothing about the app that uses it.

```rust
self_egui::theme::install(&ctx, Labels { close: "Close", menu: "Menu" }); // once, at the start

use self_egui::theme::Labels;
use self_egui::widgets::{Button, Variant};
if ui.add(Button::new(Variant::Primary, "Save")).clicked() { /* … */ }
```

- `tokens` has SELF's colors for light and dark, its sizes for both densities, and its durations.
- `theme` loads the fonts, keeps the few words the widgets show themselves, and sets egui's own styles. egui follows the system's choice of light or dark.
- `widgets` has the workbench frame (`sidebar`, which takes the app's name and its icon file, a 48 grid with two paths of absolute `M`, `L`, `C` and `Z` commands: the pebble and the drawing on it, `main_area`, `page_head`, and `top_bar` for narrow windows), the `wordmark` for a window without that frame, the sheet under a page's head (`sheet`, `inset` for what keeps off its edges, `sheet_foot`), `Button`, `NavItem`, `rows` with `Row` (a Desk table's rows), `dialog` with its `Head` and a `dialog_section` for each function, `progress`, `facts` (a Description list), `chip`, `dot`, `meter`, `notice`, `Icon`, `work_area` and what forms need: `fieldset`, `field`, `field_beside`, `text_input`, `segmented`, `wide_segmented`, `select` and `checkbox`, and `context_menu` for a right click. More are added when an app needs them.

## Update to a new SELF version

```powershell
cargo run -p self-egui-gen -- path\to\designs\systems\self
```

This writes `src/tokens.rs` and `DESIGN_SYSTEM_VERSION` from SELF's token files, with the colors of its default theme, Plum and sky, `src/drawing.rs`, the wordmark's shapes, from its `brand/wordmark.json`, and `src/hand_drawn.rs`, the sidebar's edge and divider and the five focus boxes, from its `drawings/room.json`. Changes to components are in SELF's changelog and have to be applied to the widgets by hand.

## Differences from SELF

- Glass (header, sidebar, footer and menus) is opaque. egui can't blur what is behind it.
- The wordmark is drawn into a texture at the screen's scale, because egui can't fill the letters' outlines itself.
- The wordmark isn't a link, so its underscore shows only under the pointer. It blinks there even when the system asks for less motion, which egui doesn't report.
- The five focus boxes go in turn to whatever takes focus next, not to neighbors by their position.
- A dialog keeps its actions at the end of its foot in every window, because it is never under 512 wide.
- A narrow window has a Menu button in its top bar instead of a Tab bar at the bottom.
- A sheet keeps SELF's insets for a narrow window, 16, at every width.
- A sheet's content ends 16 above the window's edge, not 40, because it fills the window instead of scrolling.
- A `fieldset` is a Section: it brings the sheet's inset and the hairline over it.
- `meter` has only the size for a table cell, 64 wide.
- A one-line notice is 48 high, with its text centered on the close button.
- egui places text by its own baseline rules.

## License

Anyone may use, change and share this for free for noncommercial purposes. Selling it or using it commercially is not allowed. The terms are [PolyForm Noncommercial 1.0.0](LICENSE).

Companies can ask for a commercial license at [hazylua@proton.me](mailto:hazylua@proton.me).

The fonts have their own license, the SIL Open Font License 1.1: [IBM Plex Sans 3.006](fonts/ibm-plex-sans/OFL.txt), [IBM Plex Serif 3.006](fonts/ibm-plex-serif/OFL.txt) and [Lilex 2.630](fonts/lilex/OFL.txt). So do the wordmark's letters, which are outlines of [Familjen Grotesk](wordmark-LICENSE.txt). The icons are drawn after [Lucide](https://lucide.dev), under the [ISC License](icons/LICENSE). The YouTube icon is the exception: it belongs to Google.
