use egui::{
    Align, Color32, CornerRadius, Frame, Id, Layout, Margin, Modal, Popup, Rect, ScrollArea, Sense,
    Shadow, Stroke, Ui, UiBuilder, vec2,
};

use super::{Button, Icon, Tone};
use crate::tokens::Colors;
use crate::{theme, tokens};

const WIDTH: f32 = 520.0;
const PAGE_MARGIN: f32 = 16.0;
const PADDING: f32 = 24.0;
const ROW_PADDING: f32 = 16.0;
const MARK: f32 = 40.0;
const GLYPH: f32 = 20.0;
const HEAD_GAP: f32 = 12.0;
const TITLE_GAP: f32 = 8.0;
const SECTION_GAP: f32 = 12.0;
const ACTION_GAP: f32 = 8.0;
const BORDERS: f32 = 2.0;
const FOOT: f32 = tokens::SIZE_CONTROL_H + 2.0 * ROW_PADDING;

pub struct Head<'a> {
    pub icon: Icon,
    pub tone: Tone,
    pub title: &'a str,
    pub detail: &'a str,
}

pub fn dialog<R>(
    ui: &Ui,
    head: &Head,
    sections: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let colors = theme::colors(ui);
    let shadow = Shadow { offset: [0, 6], blur: 0, spread: 0, color: colors.shadow_modal };
    let frame = Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .shadow(shadow);
    let modal = Modal::new(Id::unique("self-dialog")).backdrop_color(colors.scrim).frame(frame);
    let is_list_open = Popup::is_any_open(ui.ctx());
    let shown = modal.show(ui.ctx(), |ui| {
        let page = ui.ctx().content_rect().size() - vec2(2.0, 2.0) * PAGE_MARGIN;
        ui.set_width(page.x.min(WIDTH) - BORDERS);
        ui.set_max_height(page.y - BORDERS);
        ui.spacing_mut().item_spacing.y = 0.0;
        let top = ui.cursor().top();
        let closed = show_head(ui, head);
        let room = page.y - BORDERS - (ui.cursor().top() - top) - FOOT;
        ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, sections);
        (closed, foot(ui, actions))
    });
    let (closed, decision) = shown.inner;
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    (!closed && (!escaped || is_list_open)).then_some(decision)
}

pub fn dialog_section<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let line = Stroke::new(1.0, theme::colors(ui).border);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() + 0.5, line);
    Frame::new()
        .inner_margin(Margin::same(PADDING as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = SECTION_GAP;
            content(ui)
        })
        .inner
}

fn show_head(ui: &mut Ui, head: &Head) -> bool {
    let colors = theme::colors(ui);
    let beside = PADDING + MARK + HEAD_GAP + HEAD_GAP + tokens::SIZE_CONTROL_H + ROW_PADDING;
    let width = ui.available_width() - beside;
    let lay_out =
        |text: &str, font, color| ui.painter().layout(text.to_owned(), font, color, width);
    let title = lay_out(head.title, theme::semibold(tokens::SIZE_TYPE_TITLE), colors.text);
    let detail = (!head.detail.is_empty())
        .then(|| lay_out(head.detail, theme::sans(tokens::SIZE_TYPE_SMALL), colors.text_muted));
    let words = title.size().y + detail.as_ref().map_or(0.0, |detail| TITLE_GAP + detail.size().y);
    let height = words.max(MARK) + 2.0 * ROW_PADDING;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());

    let mark = Rect::from_min_size(
        egui::pos2(row.left() + PADDING, row.center().y - MARK / 2.0),
        vec2(MARK, MARK),
    );
    let (fill, glyph) = mark_colors(head.tone, colors);
    ui.painter().rect_filled(mark, CornerRadius::same(tokens::SIZE_RADIUS_CTL as u8), fill);
    let glyph_rect = Rect::from_center_size(mark.center(), vec2(GLYPH, GLYPH));
    head.icon.paint(ui.painter(), glyph_rect, glyph);

    let mut at = egui::pos2(mark.right() + HEAD_GAP, row.center().y - words / 2.0);
    let title_height = title.size().y;
    ui.painter().galley(at, title, Color32::PLACEHOLDER);
    if let Some(detail) = detail {
        at.y += title_height + TITLE_GAP;
        ui.painter().galley(at, detail, Color32::PLACEHOLDER);
    }
    let place = row.with_max_x(row.right() - ROW_PADDING);
    let layout = Layout::right_to_left(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(place).layout(layout), |ui| {
        ui.add(Button::icon(Icon::Close, theme::labels(ui).close)).clicked()
    })
    .inner
}

fn foot<R>(ui: &mut Ui, actions: impl FnOnce(&mut Ui) -> R) -> R {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOT), Sense::hover());
    let line = Stroke::new(1.0, theme::colors(ui).border);
    ui.painter().hline(row.x_range(), row.top() + 0.5, line);
    let place = row.shrink2(vec2(PADDING, ROW_PADDING));
    let layout = Layout::right_to_left(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(place).layout(layout), |ui| {
        ui.spacing_mut().item_spacing.x = ACTION_GAP;
        actions(ui)
    })
    .inner
}

fn mark_colors(tone: Tone, colors: &Colors) -> (Color32, Color32) {
    match tone {
        Tone::Neutral | Tone::Accent => (colors.accent_fill, colors.accent_contrast),
        Tone::Success | Tone::Warning | Tone::Danger => (tone.mark(colors), colors.surface),
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, RawInput, pos2};

    use super::*;
    use crate::theme::{Labels, install};
    use crate::widgets::Variant;

    #[test]
    fn a_dialog_that_gets_shorter_keeps_its_actions_at_the_foot() {
        let ctx = Context::default();
        install(&ctx, Labels { close: "Close", menu: "Menu" });
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let head = Head { icon: Icon::Upload, tone: Tone::Neutral, title: "Title", detail: "" };
        let show = |height: f32| {
            let mut button = Rect::NOTHING;
            for _ in 0..4 {
                let input = RawInput { screen_rect: Some(window), ..RawInput::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    let content = |ui: &mut Ui| {
                        dialog_section(ui, |ui| ui.allocate_space(vec2(10.0, height)));
                    };
                    let action = |ui: &mut Ui| {
                        button = ui.add(Button::new(Variant::Secondary, "Cancel")).rect;
                    };
                    dialog(ui, &head, content, action);
                });
                output.textures_delta.clear();
            }
            let sheet = ctx.memory(|memory| memory.area_rect(Id::unique("self-dialog")));
            (sheet.expect("the dialog is open"), button)
        };
        let (tall, _) = show(300.0);
        let (short, button) = show(20.0);
        assert!(short.height() < tall.height() - 200.0);
        assert!((short.bottom() - button.bottom() - ROW_PADDING - 1.0).abs() < 1.0);
        let (longest, button) = show(2000.0);
        assert!(longest.height() <= window.height() - 2.0 * PAGE_MARGIN + 1.0);
        assert!(button.bottom() < longest.bottom());
    }
}
