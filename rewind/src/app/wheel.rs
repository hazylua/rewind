use eframe::egui::{Event, MouseWheelUnit, RawInput};

use crate::ffi::shell;

const POINTS_PER_LINE: f32 = 100.0 / 3.0;
const DEFAULT: u32 = 3;
const WHOLE_PAGE: u32 = u32::MAX;
const LIST_IN_WINDOW: f32 = 0.7;

/// egui scrolls the same distance for every notch, whatever Windows' mouse settings say.
/// `egui_notch` is that distance in points.
pub fn follow_windows(input: &mut RawInput, egui_notch: f32) {
    if !input.events.iter().any(|event| matches!(event, Event::MouseWheel { .. })) {
        return;
    }
    let lines = shell::wheel_lines().unwrap_or(DEFAULT);
    let characters = shell::wheel_characters().unwrap_or(DEFAULT);
    for event in &mut input.events {
        scale(event, lines, characters, egui_notch);
    }
}

fn scale(event: &mut Event, lines: u32, characters: u32, egui_notch: f32) {
    let Event::MouseWheel { unit: unit @ MouseWheelUnit::Line, delta, modifiers, .. } = event
    else {
        return;
    };
    let zooms = modifiers.command;
    if zooms {
        return;
    }
    if lines == WHOLE_PAGE && delta.y != 0.0 {
        *unit = MouseWheelUnit::Page;
        *delta *= LIST_IN_WINDOW;
        return;
    }
    delta.x *= characters as f32 * POINTS_PER_LINE / egui_notch;
    delta.y *= lines as f32 * POINTS_PER_LINE / egui_notch;
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Modifiers, MouseWheelSource, TouchPhase, Vec2, vec2};

    use super::*;

    const NOTCH: f32 = 40.0;

    fn scaled(delta: Vec2, modifiers: Modifiers, lines: u32) -> (MouseWheelUnit, Vec2) {
        let mut event = Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers,
        };
        scale(&mut event, lines, 6, NOTCH);
        let Event::MouseWheel { unit, delta, .. } = event else { unreachable!() };
        (unit, delta)
    }

    fn points(delta: Vec2, lines: u32) -> Vec2 {
        (scaled(delta, Modifiers::NONE, lines).1 * NOTCH).round()
    }

    #[test]
    fn a_notch_scrolls_as_many_lines_as_windows_says() {
        assert_eq!(points(vec2(0.0, -1.0), 3), vec2(0.0, -100.0));
        assert_eq!(points(vec2(0.0, -1.0), 9), vec2(0.0, -300.0));
        assert_eq!(points(vec2(0.0, -1.0), 0), Vec2::ZERO);
    }

    #[test]
    fn a_sideways_wheel_has_its_own_setting() {
        assert_eq!(points(vec2(1.0, 0.0), 3), vec2(200.0, 0.0));
    }

    #[test]
    fn a_page_never_skips_what_the_list_shows() {
        let page = scaled(vec2(0.0, -1.0), Modifiers::NONE, WHOLE_PAGE);
        assert_eq!(page, (MouseWheelUnit::Page, vec2(0.0, -LIST_IN_WINDOW)));
    }

    #[test]
    fn zooming_stays_as_it_is() {
        let zoom = scaled(vec2(0.0, 1.0), Modifiers::COMMAND, 9);
        assert_eq!(zoom, (MouseWheelUnit::Line, vec2(0.0, 1.0)));
    }
}
