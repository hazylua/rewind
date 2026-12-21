//! SELF's components as egui widgets.

mod button;
mod dialog;
mod dot;
mod form;
mod frame;
mod meter;
mod nav_item;
mod notice;
mod segmented;
mod sidebar;
mod work_area;

pub use button::{Button, Variant};
pub use dialog::dialog;
pub use dot::dot;
pub use form::{checkbox, field, fieldset, text_input};
pub use frame::{footer, header, main_area};
pub use meter::meter;
pub use nav_item::NavItem;
pub use notice::notice;
pub use segmented::segmented;
pub use sidebar::{has_sidebar, sidebar};
pub use work_area::{hatch, work_area};

use egui::{Color32, Response};

use crate::tokens::Colors;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Scrolls to a widget that was reached with the Tab key.
fn reveal(response: &Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

impl Tone {
    /// The color of a dot or a rail.
    fn mark(self, colors: &Colors) -> Color32 {
        match self {
            Tone::Neutral => colors.border_strong,
            Tone::Accent => colors.accent,
            Tone::Success => colors.success,
            Tone::Warning => colors.warning,
            Tone::Danger => colors.danger,
        }
    }
}
