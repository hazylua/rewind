use egui::{
    Align, Align2, Area, Frame, Id, Layout, Margin, Modal, Order, Panel, Sense, Stroke, Ui,
    UiBuilder, UiKind, vec2,
};

use super::tool_icon::tool_icon;
use super::wordmark::{wordmark, wordmark_at};
use super::{Button, Icon, Variant, chip, hand_drawn};
use crate::{theme, tokens};

const WIDTH: f32 = 240.0;
const HEAD: f32 = 56.0;
const TOP_BAR: f32 = 52.0;
const WINDOW_CUT: f32 = 1024.0;

pub fn has_sidebar(ui: &Ui) -> bool {
    ui.ctx().content_rect().width() >= WINDOW_CUT
}

pub fn top_bar(ui: &mut Ui, tool: &str, open: &mut bool, status: impl FnOnce(&mut Ui)) {
    if has_sidebar(ui) {
        return;
    }
    let margin = Margin { left: 16, right: 8, top: 0, bottom: 0 };
    let frame = Frame::new().fill(theme::colors(ui).bg).inner_margin(margin);
    let panel = Panel::top("self-top-bar").resizable(false).exact_size(TOP_BAR);
    panel.frame(frame).show(ui, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0 * tokens::SIZE_SPACE;
            wordmark(ui, tool);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Button::new(Variant::Ghost, theme::labels(ui).menu)).clicked() {
                    *open = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), status);
            });
        });
    });
}

pub fn sidebar(
    ui: &mut Ui,
    (tool, icon): (&str, &'static str),
    version: &str,
    open: &mut bool,
    places: impl FnOnce(&mut Ui),
    foot: impl FnOnce(&mut Ui),
) {
    let colors = theme::colors(ui);
    let frame = Frame::new().fill(colors.glass);
    if has_sidebar(ui) {
        *open = false;
        let panel = Panel::left("self-sidebar").resizable(false).exact_size(WIDTH);
        let panel = panel.show_separator_line(false).frame(frame);
        let shown = panel.show(ui, |ui| parts(ui, (tool, icon), version, false, places, foot));
        hand_drawn::sidebar_edge(ui, shown.response.rect);
        return;
    }
    if !*open {
        return;
    }
    let id = Id::unique("self-sidebar-drawer");
    let size = vec2(WIDTH, ui.ctx().content_rect().height());
    let area = Area::new(id)
        .kind(UiKind::Modal)
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_TOP, vec2(0.0, 0.0));
    let drawer = Modal::new(id)
        .area(area)
        .backdrop_color(colors.scrim)
        .frame(frame.stroke(Stroke::new(1.0, colors.border)))
        .show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let whole = UiBuilder::new().max_rect(rect);
            ui.scope_builder(whole, |ui| parts(ui, (tool, icon), version, true, places, foot)).inner
        });
    if drawer.inner || drawer.should_close() {
        *open = false;
    }
}

fn parts(
    ui: &mut Ui,
    (tool, icon): (&str, &'static str),
    version: &str,
    closable: bool,
    places: impl FnOnce(&mut Ui),
    foot: impl FnOnce(&mut Ui),
) -> bool {
    let head = Frame::new().inner_margin(Margin {
        left: 16,
        right: if closable { 8 } else { 16 },
        top: 0,
        bottom: 0,
    });
    let head = Panel::top("self-sidebar-head").exact_size(HEAD).frame(head);
    let closed = head.resizable(false).show_separator_line(false).show(ui, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0 * tokens::SIZE_SPACE;
            wordmark_at(ui, tool, tokens::SIZE_WORDMARK_SIDEBAR);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let closed = closable
                    && ui.add(Button::icon(Icon::Close, theme::labels(ui).close)).clicked();
                tool_icon(ui, icon);
                closed
            })
            .inner
        })
        .inner
    });
    hand_drawn::divider(ui, closed.response.rect);
    let frame = Frame::new().inner_margin(Margin::same(12));
    let bottom = ui.max_rect().bottom();
    let shown = Panel::bottom("self-sidebar-foot").resizable(false).frame(frame).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.visuals_mut().override_text_color = Some(theme::colors(ui).text_muted);
        let small = theme::sans(tokens::SIZE_TYPE_SMALL);
        ui.style_mut().text_styles.insert(egui::TextStyle::Body, small);
        foot(ui);
        chip(ui, version);
    });
    if (shown.response.rect.bottom() - bottom).abs() > 1.0 {
        ui.ctx().request_discard("the sidebar's foot changed height");
    }
    let around = Margin { left: 8, right: 8, top: 12, bottom: 4 };
    Frame::new().inner_margin(around).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = tokens::SIZE_SPACE / 2.0;
        places(ui);
    });
    closed.inner
}

#[cfg(test)]
mod tests {
    use egui::{Context, RawInput, Rect, pos2};

    use super::*;
    use crate::theme::Labels;

    #[test]
    fn a_foot_that_changes_height_stays_at_the_bottom() {
        let ctx = Context::default();
        theme::install(&ctx, Labels { close: "Close", menu: "Menu" });
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(1264.0, 761.0));
        let mut room = None;
        for lines in [3, 3, 4, 3] {
            let input = RawInput { screen_rect: Some(window), ..RawInput::default() };
            let mut last = 0.0;
            let mut output = ctx.run_ui(input, |ui| {
                sidebar(
                    ui,
                    ("tool", "<svg/>"),
                    "1.0.0",
                    &mut false,
                    |_| {},
                    |ui| {
                        for _ in 0..lines {
                            last = ui.label("A line").rect.bottom();
                        }
                    },
                );
            });
            output.textures_delta.clear();
            let end = window.bottom() - 12.0 - last;
            let first = *room.get_or_insert(end);
            assert!((end - first).abs() <= 1.0, "{lines} lines end {end} above the bottom");
        }
    }
}
