use egui::{Id, Rect, Response, Ui};

use super::hand_drawn;
use crate::hand_drawn::FOCUS_BOXES;

pub(super) fn focus_box(ui: &Ui, response: &Response, around: Rect, gap: f32) {
    if !response.has_focus() {
        return;
    }
    let drawing = turn(ui, response.id);
    hand_drawn::focus_box(ui, around.expand(gap), &FOCUS_BOXES[drawing % FOCUS_BOXES.len()]);
}

fn turn(ui: &Ui, focused: Id) -> usize {
    ui.data_mut(|data| {
        let last = data.get_temp_mut_or(Id::unique("self-focus-turn"), (focused, 0));
        if last.0 != focused {
            *last = (focused, last.1 + 1);
        }
        last.1
    })
}
