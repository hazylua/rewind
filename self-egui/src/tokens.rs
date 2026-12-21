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
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub brand: Color32,
    pub brand_haze: Color32,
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
    pub size_type_base: f32,
    pub line_height_type_base: f32,
    pub size_radius_card: f32,
    pub size_rail_edge: f32,
    pub size_rail_bar: f32,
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
