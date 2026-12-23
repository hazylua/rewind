use std::sync::Arc;

use egui::style::{ScrollStyle, WidgetVisuals};
use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Margin,
    Shadow, Stroke, Style, TextStyle, Theme, Ui, vec2,
};

use crate::tokens::{self, Colors};

const SANS: &str = "IBM Plex Sans";
const SANS_MEDIUM: &str = "IBM Plex Sans Medium";
const SANS_SEMIBOLD: &str = "IBM Plex Sans SemiBold";
const DISPLAY: &str = "IBM Plex Serif";
const MONO: &str = "Lilex";

#[derive(Clone, Copy)]
pub struct Labels {
    pub close: &'static str,
    pub menu: &'static str,
}

pub fn install(ctx: &Context, labels: Labels) {
    ctx.data_mut(|data| data.insert_temp(Id::NULL, labels));
    ctx.set_fonts(fonts());
    for (theme, colors) in [(Theme::Light, &tokens::LIGHT), (Theme::Dark, &tokens::DARK)] {
        ctx.style_mut_of(theme, |style| apply(style, colors));
    }
}

pub fn colors(ui: &Ui) -> &'static Colors {
    if ui.visuals().dark_mode { &tokens::DARK } else { &tokens::LIGHT }
}

pub fn labels(ui: &Ui) -> Labels {
    let labels = ui.ctx().data(|data| data.get_temp(Id::NULL));
    labels.expect("install stores the labels")
}

pub fn sans(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    named(SANS_MEDIUM, size)
}

pub fn semibold(size: f32) -> FontId {
    named(SANS_SEMIBOLD, size)
}

pub fn display(size: f32) -> FontId {
    named(DISPLAY, size)
}

fn named(name: &'static str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(name.into()))
}

const SCROLLBAR: f32 = 4.0;

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn mix(color: Color32, over: Color32, amount: f32) -> Color32 {
    let channel = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
    };
    Color32::from_rgb(
        channel(color.r(), over.r()),
        channel(color.g(), over.g()),
        channel(color.b(), over.b()),
    )
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let medium = include_bytes!("../fonts/ibm-plex-sans/IBMPlexSans-Medium.ttf");
    let semibold = include_bytes!("../fonts/ibm-plex-sans/IBMPlexSans-SemiBold.ttf");
    let display = include_bytes!("../fonts/ibm-plex-serif/IBMPlexSerif-Regular.ttf");
    for (name, data) in
        [(SANS_MEDIUM, &medium[..]), (SANS_SEMIBOLD, &semibold[..]), (DISPLAY, &display[..])]
    {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(data)));
        let family = [name.to_owned()].into_iter().chain(fallbacks.clone()).collect();
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    let sans = include_bytes!("../fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf");
    let mono = include_bytes!("../fonts/lilex/Lilex-Regular.ttf");
    for (name, family, data) in
        [(SANS, FontFamily::Proportional, &sans[..]), (MONO, FontFamily::Monospace, &mono[..])]
    {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(data)));
        fonts.families.entry(family).or_default().insert(0, name.to_owned());
    }
    fonts
}

fn apply(style: &mut Style, colors: &Colors) {
    style.text_styles = [
        (TextStyle::Small, sans(tokens::SIZE_TYPE_META)),
        (TextStyle::Body, sans(tokens::SIZE_TYPE_BODY)),
        (TextStyle::Button, sans(tokens::SIZE_TYPE_BODY)),
        (TextStyle::Heading, sans(tokens::SIZE_TYPE_TITLE)),
        (TextStyle::Monospace, mono(tokens::SIZE_TYPE_SMALL)),
    ]
    .into();
    style.animation_time = tokens::DURATION_FAST;

    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(2.0, 2.0) * tokens::SIZE_SPACE;
    spacing.button_padding = vec2(3.0, 1.0) * tokens::SIZE_SPACE;
    spacing.interact_size.y = tokens::SIZE_CONTROL_H;
    spacing.window_margin = Margin::same(12);
    spacing.scroll = ScrollStyle {
        floating: true,
        bar_width: SCROLLBAR,
        floating_width: SCROLLBAR,
        bar_inner_margin: 2.0,
        bar_outer_margin: 2.0,
        floating_allocated_width: 8.0,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        dormant_handle_opacity: 1.0,
        active_handle_opacity: 1.0,
        interact_handle_opacity: 1.0,
        ..ScrollStyle::solid()
    };

    let hairline = Stroke::new(1.0, colors.border);
    let control = |fill, border, text| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0, border),
        corner_radius: CornerRadius::same(tokens::SIZE_RADIUS_CTL as u8),
        fg_stroke: Stroke::new(1.0, text),
        expansion: 0.0,
    };
    let visuals = &mut style.visuals;
    visuals.widgets.noninteractive = control(colors.surface, colors.border, colors.text);
    visuals.widgets.inactive = control(colors.surface, colors.border, colors.text);
    visuals.widgets.hovered = control(colors.surface, colors.border_strong, colors.text);
    visuals.widgets.active = visuals.widgets.hovered;
    visuals.widgets.open = visuals.widgets.hovered;
    visuals.widgets.inactive.bg_fill = mix(colors.bg, colors.border_strong, 0.5);
    visuals.widgets.hovered.bg_fill = colors.border_strong;
    visuals.widgets.active.bg_fill = colors.text_muted;
    visuals.selection.bg_fill = mix(colors.surface, colors.accent, 0.2);
    visuals.selection.stroke = Stroke::new(1.0, colors.text);
    visuals.weak_text_color = Some(colors.text_muted);
    visuals.hyperlink_color = colors.accent;
    visuals.faint_bg_color = colors.surface_2;
    visuals.extreme_bg_color = colors.bg;
    visuals.warn_fg_color = colors.warning;
    visuals.error_fg_color = colors.danger;
    visuals.panel_fill = colors.bg;
    visuals.window_fill = colors.surface;
    visuals.window_stroke = hairline;
    let card = CornerRadius::same(tokens::COMPACT.size_radius_card as u8);
    visuals.window_corner_radius = card;
    visuals.menu_corner_radius = card;
    let shadow = Shadow { offset: [0, 3], blur: 0, spread: 0, color: colors.shadow_pop };
    visuals.window_shadow = shadow;
    visuals.popup_shadow = shadow;
    visuals.disabled_alpha = tokens::OPACITY_DISABLED;
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABELS: Labels = Labels { close: "Close", menu: "Menu" };

    #[test]
    fn every_font_loads_and_has_what_a_timecode_needs() {
        let ctx = Context::default();
        install(&ctx, LABELS);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for font in [sans(14.0), medium(14.0), semibold(14.0), display(14.0), mono(14.0)] {
                ui.fonts_mut(|fonts| assert!(fonts.has_glyphs(&font, "0123456789:.-abc")));
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn digits_share_one_width() {
        let ctx = Context::default();
        install(&ctx, LABELS);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for font in [sans(14.0), medium(14.0), mono(14.0)] {
                let widths = ui.fonts_mut(|fonts| {
                    ('0'..='9').map(|digit| fonts.glyph_width(&font, digit)).collect::<Vec<_>>()
                });
                assert!(widths.iter().all(|width| *width == widths[0]));
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn mixes_colors() {
        assert_eq!(mix(Color32::BLACK, Color32::WHITE, 0.5), Color32::from_rgb(128, 128, 128));
        assert_eq!(mix(Color32::RED, Color32::BLUE, 0.0), Color32::RED);
    }
}
