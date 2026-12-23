use std::sync::Arc;

use egui::{
    Align2, Galley, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};

use crate::{theme, tokens};

const KEY: f32 = 20.0;
const PADDING: f32 = 5.0;
const BETWEEN_KEYS: f32 = 2.0;
const BEFORE_NAME: f32 = 6.0;
const BETWEEN: f32 = 16.0;
const ROW: f32 = 24.0;

pub struct Shortcut<'a> {
    pub keys: &'a [&'a str],
    pub name: &'a str,
}

struct Placed {
    keys: Vec<Arc<Galley>>,
    name: Arc<Galley>,
    x: f32,
    row: usize,
}

pub fn shortcuts(ui: &mut Ui, all: &[Shortcut]) -> Response {
    let colors = theme::colors(ui);
    let font = theme::sans(tokens::SIZE_TYPE_META);
    let text =
        |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), colors.text_muted);
    let room = ui.available_width();
    let (mut x, mut row) = (0.0, 0);
    let mut placed = Vec::new();
    for shortcut in all {
        let keys: Vec<_> = shortcut.keys.iter().map(|key| text(key)).collect();
        let name = text(shortcut.name);
        let width = keys.iter().map(|key| key_width(key) + BETWEEN_KEYS).sum::<f32>()
            - BETWEEN_KEYS
            + BEFORE_NAME
            + name.size().x;
        if x > 0.0 && x + width > room {
            (x, row) = (0.0, row + 1);
        }
        placed.push(Placed { keys, name, x, row });
        x += width + BETWEEN;
    }
    let (rect, response) =
        ui.allocate_exact_size(vec2(room, (row + 1) as f32 * ROW), Sense::hover());
    response.widget_info(|| {
        let line = |shortcut: &Shortcut| format!("{} {}", shortcut.keys.join(" "), shortcut.name);
        let lines: Vec<_> = all.iter().map(line).collect();
        WidgetInfo::labeled(Role::Label, ui.is_enabled(), lines.join(", "))
    });
    let painter = ui.painter();
    for Placed { keys, name, x, row } in placed {
        let middle = rect.top() + (row as f32 + 0.5) * ROW;
        let mut left = rect.left() + x;
        for key in keys {
            let size = vec2(key_width(&key), KEY);
            let cap = Rect::from_min_size(pos2(left, middle - KEY / 2.0), size);
            let hairline = Stroke::new(1.0, colors.border);
            let radius = tokens::SIZE_RADIUS_CTL;
            painter.rect(cap, radius, colors.surface_2, hairline, StrokeKind::Inside);
            let corner = Align2::CENTER_CENTER.anchor_size(cap.center(), key.size()).min;
            painter.galley(corner, key, colors.text_muted);
            left = cap.right() + BETWEEN_KEYS;
        }
        let corner = pos2(left - BETWEEN_KEYS + BEFORE_NAME, middle - name.size().y / 2.0);
        painter.galley(corner, name, colors.text_muted);
    }
    response
}

fn key_width(key: &Galley) -> f32 {
    (key.size().x + 2.0 * PADDING).max(KEY)
}

#[cfg(test)]
mod tests {
    use egui::{Context, RawInput};

    use super::*;

    fn height(width: f32) -> f32 {
        let (ctx, mut height) = (Context::default(), 0.0);
        theme::install(&ctx, theme::Labels { close: "Close", menu: "Menu" });
        for _ in 0..2 {
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                ui.set_max_width(width);
                let all = [("A", "First"), ("B", "Second"), ("C", "Third")];
                let keys = all.map(|(key, name)| ([key], name));
                let all: Vec<_> = keys.iter().map(|(keys, name)| Shortcut { keys, name }).collect();
                height = shortcuts(ui, &all).rect.height();
            });
            output.textures_delta.clear();
        }
        height
    }

    #[test]
    fn shortcuts_that_do_not_fit_go_to_the_next_row() {
        assert_eq!(height(600.0), ROW);
        assert_eq!(height(150.0), 2.0 * ROW);
        assert_eq!(height(10.0), 3.0 * ROW);
    }
}
