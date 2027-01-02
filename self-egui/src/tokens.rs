use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub glass: Color32,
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
    pub shadow_modal: Color32,
    pub shadow_edge: Color32,
    pub scrim: Color32,
}

pub const LIGHT: Colors = Colors {
    bg: Color32::from_rgb(206, 216, 229),
    surface: Color32::from_rgb(255, 255, 255),
    surface_2: Color32::from_rgb(235, 238, 244),
    glass: Color32::from_rgb(206, 216, 229),
    border: Color32::from_rgb(199, 204, 213),
    border_strong: Color32::from_rgb(130, 108, 122),
    text: Color32::from_rgb(47, 27, 43),
    text_muted: Color32::from_rgb(91, 72, 86),
    accent: Color32::from_rgb(47, 27, 43),
    accent_hover: Color32::from_rgb(26, 8, 23),
    accent_contrast: Color32::from_rgb(255, 255, 255),
    accent_fill: Color32::from_rgb(52, 31, 47),
    accent_fill_hover: Color32::from_rgb(78, 54, 72),
    success: Color32::from_rgb(55, 87, 94),
    warning: Color32::from_rgb(120, 71, 30),
    danger: Color32::from_rgb(128, 61, 82),
    brand: Color32::from_rgb(104, 93, 174),
    brand_haze: Color32::from_rgb(104, 84, 98),
    brand_scheme_end: Color32::from_rgb(161, 153, 213),
    brand_tint: Color32::from_rgb(179, 195, 212),
    shadow_pop: Color32::from_black_alpha(41),
    shadow_modal: Color32::from_black_alpha(112),
    shadow_edge: Color32::from_black_alpha(18),
    scrim: Color32::from_black_alpha(115),
};

pub const DARK: Colors = Colors {
    bg: Color32::from_rgb(19, 16, 22),
    surface: Color32::from_rgb(30, 26, 33),
    surface_2: Color32::from_rgb(44, 40, 47),
    glass: Color32::from_rgb(19, 16, 22),
    border: Color32::from_rgb(55, 51, 58),
    border_strong: Color32::from_rgb(133, 127, 136),
    text: Color32::from_rgb(235, 227, 230),
    text_muted: Color32::from_rgb(171, 177, 185),
    accent: Color32::from_rgb(220, 227, 237),
    accent_hover: Color32::from_rgb(255, 255, 255),
    accent_contrast: Color32::from_rgb(26, 22, 29),
    accent_fill: Color32::from_rgb(200, 211, 223),
    accent_fill_hover: Color32::from_rgb(220, 230, 243),
    success: Color32::from_rgb(170, 198, 204),
    warning: Color32::from_rgb(239, 181, 138),
    danger: Color32::from_rgb(229, 156, 176),
    brand: Color32::from_rgb(172, 162, 237),
    brand_haze: Color32::from_rgb(162, 166, 173),
    brand_scheme_end: Color32::from_rgb(114, 108, 159),
    brand_tint: Color32::from_rgb(46, 61, 75),
    shadow_pop: Color32::from_black_alpha(153),
    shadow_modal: Color32::from_rgb(44, 40, 47),
    shadow_edge: Color32::from_black_alpha(102),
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
pub const SIZE_WORDMARK_TITLE: f32 = 22.0;
pub const SIZE_WORDMARK_SIDEBAR: f32 = 30.0;
pub const SIZE_WORDMARK_ICON: f32 = 34.0;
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
