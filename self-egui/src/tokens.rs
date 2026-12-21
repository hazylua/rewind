//! SELF 25.0.0, written by `self-egui/gen`. Don't edit it by hand.

use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    /// The ground everything sits on.
    pub bg: Color32,
    /// Sheets on the ground.
    pub surface: Color32,
    /// A step up from a sheet: secondary buttons, hover.
    pub surface_2: Color32,
    /// Header, sidebar and footer.
    pub room: Color32,
    /// Hairlines.
    pub border: Color32,
    /// Hairlines that have to be seen.
    pub border_strong: Color32,
    /// Text.
    pub text: Color32,
    /// Labels and metadata.
    pub text_muted: Color32,
    /// Selection, focus and the main action.
    pub accent: Color32,
    /// `accent` under the pointer.
    pub accent_hover: Color32,
    /// Text on `accent`.
    pub accent_contrast: Color32,
    /// Good.
    pub success: Color32,
    /// Needs attention.
    pub warning: Color32,
    /// Bad.
    pub danger: Color32,
    /// A mark of identity, never text or state.
    pub brand: Color32,
    /// "hazy" and "://" in the wordmark.
    pub brand_haze: Color32,
    /// Under a floating layer.
    pub shadow_pop: Color32,
}

pub const LIGHT: Colors = Colors {
    bg: Color32::from_rgb(240, 240, 243),
    surface: Color32::from_rgb(255, 255, 255),
    surface_2: Color32::from_rgb(228, 229, 232),
    room: Color32::from_rgb(240, 240, 243),
    border: Color32::from_rgb(211, 212, 215),
    border_strong: Color32::from_rgb(129, 135, 141),
    text: Color32::from_rgb(15, 17, 19),
    text_muted: Color32::from_rgb(91, 98, 103),
    accent: Color32::from_rgb(6, 18, 26),
    accent_hover: Color32::from_rgb(47, 59, 68),
    accent_contrast: Color32::from_rgb(255, 255, 255),
    success: Color32::from_rgb(0, 105, 78),
    warning: Color32::from_rgb(117, 94, 0),
    danger: Color32::from_rgb(181, 31, 71),
    brand: Color32::from_rgb(191, 90, 0),
    brand_haze: Color32::from_rgb(91, 103, 113),
    shadow_pop: Color32::from_black_alpha(41),
};

pub const DARK: Colors = Colors {
    bg: Color32::from_rgb(6, 8, 9),
    surface: Color32::from_rgb(17, 20, 22),
    surface_2: Color32::from_rgb(34, 36, 38),
    room: Color32::from_rgb(6, 8, 9),
    border: Color32::from_rgb(36, 38, 40),
    border_strong: Color32::from_rgb(116, 122, 128),
    text: Color32::from_rgb(223, 223, 226),
    text_muted: Color32::from_rgb(160, 167, 173),
    accent: Color32::from_rgb(240, 247, 255),
    accent_hover: Color32::from_rgb(255, 255, 255),
    accent_contrast: Color32::from_rgb(6, 18, 26),
    success: Color32::from_rgb(112, 195, 163),
    warning: Color32::from_rgb(212, 182, 86),
    danger: Color32::from_rgb(255, 115, 138),
    brand: Color32::from_rgb(218, 109, 25),
    brand_haze: Color32::from_rgb(202, 214, 225),
    shadow_pop: Color32::from_black_alpha(153),
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    /// Running text.
    pub size_type_base: f32,
    /// Line height of paragraphs, times the size.
    pub line_height_type_base: f32,
    /// Corners of containers.
    pub size_radius_card: f32,
    /// Width of a notice's rail as its edge.
    pub size_rail_edge: f32,
    /// Width of a notice's rail as a separate bar.
    pub size_rail_bar: f32,
    /// Padding at the start of a notice.
    pub size_notice_start: f32,
}

pub const COMPACT: Density = Density {
    size_type_base: 14.0,
    line_height_type_base: 1.45,
    size_radius_card: 2.0,
    size_rail_edge: 3.0,
    size_rail_bar: 0.0,
    size_notice_start: 12.0,
};

pub const ROOMY: Density = Density {
    size_type_base: 16.0,
    line_height_type_base: 1.55,
    size_radius_card: 4.0,
    size_rail_edge: 0.0,
    size_rail_bar: 3.0,
    size_notice_start: 32.0,
};

// Sizes are in points and durations in seconds.
pub const SIZE_TYPE_META: f32 = 12.0;
pub const SIZE_TYPE_SMALL: f32 = 13.0;
pub const SIZE_TYPE_BODY: f32 = 14.0;
pub const SIZE_TYPE_PROSE: f32 = 16.0;
pub const SIZE_TYPE_TITLE: f32 = 18.0;
pub const SIZE_TYPE_DISPLAY: f32 = 40.0;
pub const LINE_HEIGHT_TYPE_META: f32 = 1.4;
pub const LINE_HEIGHT_TYPE_SMALL: f32 = 1.45;
pub const LINE_HEIGHT_TYPE_BODY: f32 = 1.45;
pub const LINE_HEIGHT_TYPE_PROSE: f32 = 1.55;
pub const LINE_HEIGHT_TYPE_TITLE: f32 = 1.3;
pub const LINE_HEIGHT_TYPE_DISPLAY: f32 = 1.2;
pub const SIZE_SPACE: f32 = 4.0;
pub const SIZE_RADIUS_CTL: f32 = 2.0;
pub const SIZE_CONTROL_H: f32 = 28.0;
pub const SIZE_RAIL: f32 = 3.0;
pub const OPACITY_DISABLED: f32 = 0.55;
pub const OPACITY_FADED: f32 = 0.7;
pub const DURATION_FAST: f32 = 0.12;
pub const DURATION_ENTER: f32 = 0.2;
