use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub room: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_contrast: Color32,
    pub accent_fill: Color32,
    pub accent_fill_hover: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub brand: Color32,
    pub brand_haze: Color32,
    pub brand_scheme_end: Color32,
    pub brand_tint: Color32,
    pub shadow_pop: Color32,
    pub scrim: Color32,
}

pub const LIGHT: Colors = Colors {
    bg: Color32::from_rgb(245, 240, 233),
    surface: Color32::from_rgb(255, 255, 255),
    surface_2: Color32::from_rgb(240, 234, 227),
    room: Color32::from_rgb(245, 240, 233),
    border: Color32::from_rgb(225, 220, 213),
    border_strong: Color32::from_rgb(139, 134, 122),
    text: Color32::from_rgb(33, 31, 27),
    text_muted: Color32::from_rgb(98, 94, 83),
    accent: Color32::from_rgb(34, 31, 27),
    accent_hover: Color32::from_rgb(13, 11, 7),
    accent_contrast: Color32::from_rgb(255, 255, 255),
    accent_fill: Color32::from_rgb(34, 31, 27),
    accent_fill_hover: Color32::from_rgb(51, 48, 43),
    success: Color32::from_rgb(44, 106, 61),
    warning: Color32::from_rgb(128, 86, 0),
    danger: Color32::from_rgb(173, 31, 56),
    brand: Color32::from_rgb(211, 89, 17),
    brand_haze: Color32::from_rgb(106, 101, 90),
    brand_scheme_end: Color32::from_rgb(255, 149, 99),
    brand_tint: Color32::from_rgb(255, 230, 220),
    shadow_pop: Color32::from_black_alpha(41),
    scrim: Color32::from_black_alpha(115),
};

pub const DARK: Colors = Colors {
    bg: Color32::from_rgb(12, 11, 8),
    surface: Color32::from_rgb(25, 23, 20),
    surface_2: Color32::from_rgb(35, 33, 29),
    room: Color32::from_rgb(12, 11, 8),
    border: Color32::from_rgb(50, 48, 44),
    border_strong: Color32::from_rgb(121, 116, 105),
    text: Color32::from_rgb(240, 234, 227),
    text_muted: Color32::from_rgb(177, 171, 158),
    accent: Color32::from_rgb(242, 234, 227),
    accent_hover: Color32::from_rgb(255, 255, 255),
    accent_contrast: Color32::from_rgb(26, 23, 19),
    accent_fill: Color32::from_rgb(242, 234, 227),
    accent_fill_hover: Color32::from_rgb(216, 208, 202),
    success: Color32::from_rgb(153, 219, 164),
    warning: Color32::from_rgb(255, 200, 118),
    danger: Color32::from_rgb(255, 145, 151),
    brand: Color32::from_rgb(218, 94, 23),
    brand_haze: Color32::from_rgb(168, 163, 150),
    brand_scheme_end: Color32::from_rgb(162, 63, 0),
    brand_tint: Color32::from_rgb(35, 33, 29),
    shadow_pop: Color32::from_black_alpha(153),
    scrim: Color32::from_black_alpha(115),
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    pub size_type_base: f32,
    pub line_height_type_base: f32,
    pub size_radius_card: f32,
}

pub const COMPACT: Density =
    Density { size_type_base: 14.0, line_height_type_base: 1.45, size_radius_card: 6.0 };

pub const ROOMY: Density =
    Density { size_type_base: 16.0, line_height_type_base: 1.55, size_radius_card: 8.0 };

pub const SIZE_TYPE_OVERLINE: f32 = 11.0;
pub const SIZE_TYPE_META: f32 = 12.0;
pub const SIZE_TYPE_SMALL: f32 = 13.0;
pub const SIZE_TYPE_BODY: f32 = 14.0;
pub const SIZE_TYPE_PROSE: f32 = 16.0;
pub const SIZE_TYPE_TITLE: f32 = 20.0;
pub const SIZE_TYPE_HEADLINE: f32 = 28.0;
pub const SIZE_TYPE_DISPLAY: f32 = 40.0;
pub const LINE_HEIGHT_TYPE_OVERLINE: f32 = 1.4;
pub const LINE_HEIGHT_TYPE_META: f32 = 1.4;
pub const LINE_HEIGHT_TYPE_SMALL: f32 = 1.45;
pub const LINE_HEIGHT_TYPE_BODY: f32 = 1.45;
pub const LINE_HEIGHT_TYPE_PROSE: f32 = 1.55;
pub const LINE_HEIGHT_TYPE_TITLE: f32 = 1.3;
pub const LINE_HEIGHT_TYPE_HEADLINE: f32 = 1.25;
pub const LINE_HEIGHT_TYPE_DISPLAY: f32 = 1.2;
pub const SIZE_SPACE: f32 = 4.0;
pub const SIZE_RADIUS_CTL: f32 = 4.0;
pub const SIZE_CONTROL_H: f32 = 32.0;
pub const SIZE_CONTROL_H_SM: f32 = 24.0;
pub const SIZE_ICON_STROKE: f32 = 1.25;
pub const SIZE_RAIL: f32 = 3.0;
pub const OPACITY_DISABLED: f32 = 0.55;
pub const OPACITY_FADED: f32 = 0.7;
pub const DURATION_FAST: f32 = 0.12;
pub const DURATION_ENTER: f32 = 0.2;
