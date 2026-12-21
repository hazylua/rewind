//! SELF's components as egui widgets.

mod button;
mod dot;
mod frame;
mod nav_item;
mod notice;
mod sidebar;
mod work_area;

pub use button::{Button, Variant};
pub use dot::dot;
pub use frame::{footer, header, main_area};
pub use nav_item::NavItem;
pub use notice::notice;
pub use sidebar::{has_sidebar, sidebar};
pub use work_area::{hatch, work_area};

use egui::Color32;

use crate::tokens::Colors;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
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
