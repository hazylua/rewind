mod button;
mod chip;
mod dialog;
mod dot;
mod facts;
mod focus;
mod form;
mod frame;
mod hand_drawn;
mod icon;
mod menu;
mod meter;
mod nav_item;
mod notice;
mod progress;
mod rows;
mod segmented;
mod select;
mod shortcuts;
mod sidebar;
mod tool_icon;
mod wordmark;
mod work_area;

pub use button::{Button, Variant};
pub use chip::chip;
pub use dialog::{Head, dialog, dialog_section};
pub use dot::dot;
pub use facts::facts;
pub use form::{checkbox, field, field_beside, fieldset, text_input};
pub use frame::{inset, main_area, page_head, sheet, sheet_foot};
pub use icon::Icon;
pub use menu::context_menu;
pub use meter::meter;
pub use nav_item::NavItem;
pub use notice::notice;
pub use progress::progress;
pub use rows::{Row, RowResponse, rows};
pub use segmented::{segmented, wide_segmented};
pub use select::select;
pub use shortcuts::{Shortcut, shortcuts};
pub use sidebar::{has_sidebar, sidebar, top_bar};
pub use wordmark::wordmark;
pub use work_area::{hatch, work_area};

use egui::{Color32, Response};

use focus::focus_box;

use crate::tokens::Colors;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

fn reveal(response: &Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

impl Tone {
    fn mark(self, colors: &Colors) -> Color32 {
        match self {
            Tone::Neutral => colors.border_strong,
            Tone::Accent => colors.accent,
            Tone::Success => colors.success,
            Tone::Warning => colors.warning,
            Tone::Danger => colors.danger,
        }
    }

    fn icon(self) -> Icon {
        match self {
            Tone::Neutral | Tone::Accent => Icon::Info,
            Tone::Success => Icon::Check,
            Tone::Warning => Icon::Warning,
            Tone::Danger => Icon::Failure,
        }
    }
}
