//! The timeline: a ruler, a strip of thumbnails, the playhead and a scrollbar.

use std::collections::BTreeMap;
use std::sync::Arc;

use eframe::egui::{
    Align2, Color32, CursorIcon, Painter, PointerButton, Rect, Response, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::selection::Selection;
use rewind_core::time::Ticks;
use rewind_core::timeline::{Span, TimelineView, gaps, recorded, ruler_label, ruler_step};
use self_egui::widgets::hatch;
use self_egui::{theme, tokens};

use super::selection::Marks;
use super::viewer::to_image;
use crate::buffer::{Run, Segments};
use crate::review::{Command, Playback, Review, Screen};

const RULER: f32 = 20.0;
const STRIP: f32 = 56.0;
const SCROLLBAR: f32 = 8.0;
/// The least room between two labels on the ruler.
const LABEL: f32 = 72.0;
/// Between a thumbnail's edge and the strip's.
const INSET: f32 = 1.0;
/// How wide a handle of the selection is for the pointer.
const GRIP: f32 = 10.0;
/// How much one step of the mouse wheel zooms, per point it scrolls.
const ZOOM: f64 = 0.004;

#[derive(Default)]
pub struct Timeline {
    view: TimelineView,
    thumbnails: BTreeMap<SegmentId, TextureHandle>,
    /// Where the last drag asked to go, to ask only once.
    dragged_to: Option<Ticks>,
    /// The same for a handle of the selection.
    handle_at: Option<Ticks>,
}

/// Converts between points on screen and time.
#[derive(Clone, Copy)]
struct Scale {
    area: Rect,
    visible: Span,
}

impl Scale {
    fn x(&self, time: Ticks) -> f32 {
        let across = f64::from(self.area.width()) * self.visible.fraction(time);
        // Far outside is as good as infinitely far, and keeps the numbers small.
        self.area.left() + across.clamp(-1e5, 1e5) as f32
    }

    fn time(&self, x: f32) -> Ticks {
        self.visible.at(f64::from((x - self.area.left()) / self.area.width()))
    }

    fn duration(&self, points: f32) -> Ticks {
        self.time(self.area.left() + points) - self.visible.start
    }
}

impl Timeline {
    /// `selection` can be changed with its handles.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        segments: &Segments,
        runs: &[Run],
        screen: &Screen,
        review: &Review,
        selection: Option<&mut Selection>,
    ) {
        let size = vec2(ui.available_width(), RULER + STRIP + SCROLLBAR);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let ruler = Rect::from_min_size(area.min, vec2(size.x, RULER));
        let strip = Rect::from_min_size(ruler.left_bottom(), vec2(size.x, STRIP));
        let scrollbar = Rect::from_min_size(strip.left_bottom(), vec2(size.x, SCROLLBAR));
        let colors = theme::colors(ui);
        let frame = Stroke::new(1.0, colors.border);
        ui.painter().rect(strip, 0.0, colors.bg, frame, StrokeKind::Inside);
        let Some(whole) = recorded(segments) else { return };

        let track =
            ui.interact(ruler.union(strip), ui.scope_id().with("track"), Sense::click_and_drag());
        self.navigate(ui, &track, whole);
        self.scroll(ui, scrollbar, whole);
        if screen.playback != Playback::Paused {
            self.view.reveal(whole, screen.position);
        }
        let scale = Scale { area: strip, visible: self.view.visible(whole) };
        if let Some(command) = self.seek(&track, scale, whole) {
            review.send(command);
        }

        let selection = selection.map(|selection| {
            self.drag_handles(ui, scale, segments, review, selection);
            *selection
        });

        let painter = ui.painter().with_clip_rect(area);
        draw_ruler(ui, &painter, ruler, scale);
        self.draw_strip(ui, &painter.with_clip_rect(strip), segments, scale, review);
        if let Some(selection) = selection {
            draw_selection(ui, &painter, scale, segments, selection);
        }
        draw_starts(ui, &painter.with_clip_rect(strip), scale, segments, runs);
        // Follows the pointer at once, and not when the picture is ready.
        let position = self.dragged_to.or(self.handle_at).unwrap_or(screen.position);
        draw_playhead(ui, &painter, ruler, strip, scale.x(position));
        track.on_hover_cursor(CursorIcon::PointingHand);
    }

    /// The wheel zooms around the pointer. Dragging with another button than the
    /// first moves along.
    fn navigate(&mut self, ui: &Ui, track: &Response, whole: Span) {
        let scale = Scale { area: track.rect, visible: self.view.visible(whole) };
        if let Some(pointer) = track.hover_pos() {
            let scrolled = ui.input(|input| input.smooth_scroll_delta());
            if scrolled.y != 0.0 {
                let factor = (f64::from(scrolled.y) * ZOOM).exp();
                self.view.zoom(whole, factor, scale.time(pointer.x));
            }
            if scrolled.x != 0.0 {
                self.view.pan(whole, scale.duration(-scrolled.x));
            }
        }
        if track.dragged_by(PointerButton::Middle) || track.dragged_by(PointerButton::Secondary) {
            self.view.pan(whole, scale.duration(-track.drag_delta().x));
        }
    }

    fn scroll(&mut self, ui: &Ui, area: Rect, whole: Span) {
        if !self.view.is_zoomed() {
            return;
        }
        let track = Scale { area, visible: whole };
        let bar = ui.interact(area, ui.scope_id().with("scrollbar"), Sense::drag());
        if bar.dragged() {
            self.view.pan(whole, track.duration(bar.drag_delta().x));
        }
        let visible = self.view.visible(whole);
        let colors = theme::colors(ui);
        let color = if bar.dragged() {
            colors.text_muted
        } else if bar.hovered() {
            colors.border_strong
        } else {
            theme::mix(colors.bg, colors.border_strong, 0.5)
        };
        let (left, right) = (track.x(visible.start), track.x(visible.end));
        let thumb = Rect::from_min_max(
            pos2(left, area.center().y - 2.0),
            pos2(right.max(left + 16.0), area.center().y + 2.0),
        );
        ui.painter().rect_filled(thumb, 2.0, color);
    }

    fn seek(&mut self, track: &Response, scale: Scale, whole: Span) -> Option<Command> {
        let pointer = track
            .interact_pointer_pos()
            .map(|pointer| Ticks(scale.time(pointer.x).0.clamp(whole.start.0, whole.end.0)));
        let held = track.is_pointer_button_down_on()
            && track.ctx.input(|input| input.pointer.primary_down());
        if held {
            let time = pointer.filter(|time| self.dragged_to != Some(*time))?;
            self.dragged_to = Some(time);
            return Some(Command::Show { time, exact: false });
        }
        let last = self.dragged_to.take();
        // Beside a busy game a whole click can happen between two of our frames, and
        // then the button is never seen down.
        let released = last.is_some() || track.clicked_by(PointerButton::Primary);
        let time = pointer.or(last).filter(|_| released)?;
        Some(Command::Show { time, exact: true })
    }

    /// Dragging shows keyframes and letting go the exact frame, like the playhead.
    fn drag_handles(
        &mut self,
        ui: &Ui,
        scale: Scale,
        segments: &Segments,
        review: &Review,
        selection: &mut Selection,
    ) {
        for is_first in [true, false] {
            let Some(x) = handle_x(scale, segments, *selection, is_first) else { continue };
            // Outside of the selection, so that both can be reached if it's short.
            let left = if is_first { x - GRIP } else { x };
            let grip = Rect::from_min_size(pos2(left, scale.area.top()), vec2(GRIP, STRIP));
            let id = ui.scope_id().with(("handle", is_first));
            let handle = ui.interact(grip.intersect(scale.area), id, Sense::drag());
            if let Some(pointer) = handle.interact_pointer_pos()
                && handle.dragged()
                && let Some(time) = Marks::frame_time(segments, scale.time(pointer.x))
            {
                if is_first {
                    selection.move_first(time);
                } else {
                    selection.move_last(time);
                }
            }
            let mark = if is_first { selection.first() } else { selection.last() };
            if let Some(time) = mark {
                if handle.dragged() && self.handle_at != Some(time) {
                    self.handle_at = Some(time);
                    review.send(Command::Show { time, exact: false });
                }
                if handle.drag_stopped() {
                    self.handle_at = None;
                    review.send(Command::Show { time, exact: true });
                }
            }
            handle.on_hover_cursor(CursorIcon::ResizeHorizontal);
        }
    }

    fn draw_strip(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        segments: &Segments,
        scale: Scale,
        review: &Review,
    ) {
        let colors = theme::colors(ui);
        let strip = scale.area.shrink(INSET);
        let between = |start, end| {
            let (left, right) = (scale.x(start).max(strip.left()), scale.x(end).min(strip.right()));
            Rect::from_min_max(pos2(left, strip.top()), pos2(right, strip.bottom()))
        };
        self.thumbnails.retain(|id, _| segments.binary_search_by_key(id, |s| s.id).is_ok());

        // Every segment's ground comes first, since a thumbnail may reach over the
        // segments after it.
        let is_visible = |segment: &Segment| {
            segment.index.start < scale.visible.end && segment.index.end > scale.visible.start
        };
        for segment in segments.iter().filter(|segment| is_visible(segment)) {
            let ground = between(segment.index.start, segment.index.end);
            painter.rect_filled(ground, 0.0, colors.surface_2);
        }
        for (position, segment) in segments.iter().enumerate() {
            if !is_visible(segment) {
                continue;
            }
            let start = segment.index.start;
            let Some(texture) = self.thumbnail(ui, segment, review) else { continue };
            let width = strip.height() * texture.aspect_ratio();
            if !segment.id.is_multiple_of(thumbnails_apart(segment, width, scale)) {
                continue;
            }
            // It doesn't reach into a gap.
            let left = scale.x(start);
            let recorded_until = connected_end(&segments[position..], scale.time(left + width));
            let right = (left + width).min(scale.x(recorded_until));
            let shown = Rect::from_min_max(pos2(left, strip.top()), pos2(right, strip.bottom()));
            let part = Rect::from_min_max(pos2(0.0, 0.0), pos2((right - left) / width, 1.0));
            painter.image(texture.id(), shown, part, Color32::WHITE);
        }
        for gap in gaps(segments) {
            let gap = between(gap.start, gap.end);
            if gap.width() > 0.0 {
                painter.rect_filled(gap, 0.0, colors.bg);
                hatch(painter, gap, theme::mix(colors.bg, colors.text, 0.12));
            }
        }
    }

    fn thumbnail(&mut self, ui: &Ui, segment: &Segment, review: &Review) -> Option<TextureHandle> {
        if let Some(texture) = self.thumbnails.get(&segment.id) {
            return Some(texture.clone());
        }
        let picture = review.thumbnails.get(segment.id)?;
        let name = format!("thumbnail {}", segment.id);
        let texture = ui.ctx().load_texture(name, to_image(&picture), TextureOptions::LINEAR);
        self.thumbnails.insert(segment.id, texture.clone());
        Some(texture)
    }
}

/// Every how many segments there is room for a thumbnail, as a power of two. The
/// same segments keep theirs while the timeline moves, and zooming only adds or
/// removes some.
fn thumbnails_apart(segment: &Segment, width: f32, scale: Scale) -> u64 {
    let length =
        scale.x(segment.index.start + Ticks::from_seconds(2)) - scale.x(segment.index.start);
    ((width / length.max(0.01)).ceil() as u64).next_power_of_two()
}

/// Until when the recording goes on without a gap, as far as `limit`.
fn connected_end(segments: &[Arc<Segment>], limit: Ticks) -> Ticks {
    let mut end = segments[0].index.end;
    for segment in &segments[1..] {
        if end >= limit || segment.index.start > end {
            break;
        }
        end = segment.index.end;
    }
    end
}

fn draw_ruler(ui: &Ui, painter: &Painter, ruler: Rect, scale: Scale) {
    let colors = theme::colors(ui);
    let step = ruler_step(scale.visible, f64::from(ruler.width() / LABEL));
    let first = scale.visible.start.0.div_euclid(step.0);
    let last = scale.visible.end.0.div_euclid(step.0);
    let font = theme::mono(tokens::SIZE_TYPE_META);
    for mark in first..=last {
        let time = Ticks(mark * step.0);
        let x = painter.round_to_pixel_center(scale.x(time));
        painter.vline(
            x,
            ruler.bottom() - 6.0..=ruler.bottom(),
            Stroke::new(1.0, colors.border_strong),
        );
        if x >= ruler.left() {
            let position = pos2(x + 4.0, ruler.center().y);
            let label = ruler_label(time, step);
            painter.text(position, Align2::LEFT_CENTER, label, font.clone(), colors.text_muted);
        }
    }
}

/// Where a mark is: the first frame's start or the last frame's end.
fn handle_x(
    scale: Scale,
    segments: &Segments,
    selection: Selection,
    is_first: bool,
) -> Option<f32> {
    let time = match selection.span(segments) {
        Some(span) => {
            if is_first {
                span.start
            } else {
                span.end
            }
        }
        None => {
            if is_first {
                selection.first()?
            } else {
                selection.last()?
            }
        }
    };
    Some(scale.x(time))
}

fn draw_selection(
    ui: &Ui,
    painter: &Painter,
    scale: Scale,
    segments: &Segments,
    selection: Selection,
) {
    let colors = theme::colors(ui);
    let strip = scale.area;
    if let Some(span) = selection.span(segments) {
        // What isn't selected steps back.
        let veil = colors.bg.gamma_multiply(0.6);
        let (start, end) = (scale.x(span.start), scale.x(span.end));
        for (left, right) in [(strip.left(), start), (end, strip.right())] {
            let outside = Rect::from_min_max(pos2(left, strip.top()), pos2(right, strip.bottom()));
            if outside.width() > 0.0 {
                painter.rect_filled(outside.intersect(strip), 0.0, veil);
            }
        }
    }
    for is_first in [true, false] {
        let Some(x) = handle_x(scale, segments, selection, is_first) else { continue };
        let (left, right) = if is_first { (x - 3.0, x) } else { (x, x + 3.0) };
        let bar = Rect::from_min_max(pos2(left, strip.top()), pos2(right, strip.bottom()));
        painter.rect_filled(bar, 0.0, colors.accent);
        // Short arms point into the selection.
        let (from, to) = if is_first { (x, x + 5.0) } else { (x - 5.0, x) };
        for y in [strip.top(), strip.bottom() - 2.0] {
            let arm = Rect::from_min_max(pos2(from, y), pos2(to, y + 2.0));
            painter.rect_filled(arm, 0.0, colors.accent);
        }
    }
}

/// Labels where each recording starts with the date and time.
fn draw_starts(ui: &Ui, painter: &Painter, scale: Scale, segments: &Segments, runs: &[Run]) {
    let colors = theme::colors(ui);
    let strip = scale.area.shrink(INSET);
    let start = |run: &Run| {
        let position = segments.binary_search_by_key(&run.first, |segment| segment.id).ok()?;
        Some(scale.x(segments[position].index.start))
    };
    let starts: Vec<(f32, &Run)> = runs.iter().filter_map(|run| Some((start(run)?, run))).collect();
    for (position, (x, run)) in starts.iter().enumerate() {
        let x = painter.round_to_pixel_center(*x);
        painter.vline(x, strip.y_range(), Stroke::new(1.0, colors.border_strong));
        let end = starts.get(position + 1).map_or(f32::INFINITY, |(next, _)| *next);
        // Seconds don't fit on most timelines and don't help to tell runs apart.
        let time = run.started.time.get(..5).unwrap_or(&run.started.time);
        // The time alone if the next recording starts soon after this one.
        for text in [format!("{} {time}", run.started.date), time.to_owned()] {
            let font = theme::mono(tokens::SIZE_TYPE_META);
            let text = painter.layout_no_wrap(text, font, colors.text);
            let ground = Rect::from_min_size(pos2(x, strip.top()), text.size() + vec2(8.0, 4.0));
            if ground.right() < end {
                painter.rect_filled(ground, 0.0, colors.bg);
                painter.galley(ground.min + vec2(4.0, 2.0), text, colors.text);
                break;
            }
        }
    }
}

fn draw_playhead(ui: &Ui, painter: &Painter, ruler: Rect, strip: Rect, x: f32) {
    let colors = theme::colors(ui);
    let x = painter.round_to_pixel_center(x);
    let line =
        Rect::from_min_max(pos2(x - 1.0, ruler.bottom() - 6.0), pos2(x + 1.0, strip.bottom()));
    // An edge in the ground's color keeps it visible on any picture.
    painter.rect_filled(line.expand2(vec2(1.0, 0.0)), 0.0, colors.bg);
    painter.rect_filled(line, 0.0, colors.accent);
    let handle = Rect::from_center_size(pos2(x, ruler.bottom() - 1.0), vec2(9.0, 6.0));
    painter.rect_filled(handle, tokens::SIZE_RADIUS_CTL, colors.accent);
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Context, Event, Modifiers, Pos2, RawInput};
    use rewind_core::index::SegmentIndex;

    use super::*;

    fn segment(start: i64, end: i64) -> Arc<Segment> {
        let (start, end) = (Ticks::from_seconds(start), Ticks::from_seconds(end));
        let index = SegmentIndex { start, end, frames: Vec::new(), audio: None };
        Arc::new(Segment { id: 0, index, bytes: 0 })
    }

    #[test]
    fn a_thumbnail_ends_where_the_recording_stops() {
        let segments = [segment(0, 2), segment(2, 4), segment(9, 11)];
        let end = |limit| connected_end(&segments, Ticks::from_seconds(limit));
        assert_eq!(end(1), Ticks::from_seconds(2));
        assert_eq!(end(10), Ticks::from_seconds(4));
    }

    #[test]
    fn the_scale_converts_both_ways() {
        let area = Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 10.0));
        let visible = Span { start: Ticks::from_seconds(10), end: Ticks::from_seconds(30) };
        let scale = Scale { area, visible };
        assert_eq!(scale.x(Ticks::from_seconds(20)), 200.0);
        assert_eq!(scale.time(200.0), Ticks::from_seconds(20));
        assert_eq!(scale.duration(-20.0), Ticks::from_seconds(-2));
    }

    /// Runs one frame per list of events over a track of 128 points and 128 seconds.
    fn seek_commands(frames: Vec<Vec<Event>>) -> Vec<Command> {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(128.0, 20.0));
        let whole = Span { start: Ticks(0), end: Ticks::from_seconds(128) };
        let (ctx, mut timeline) = (Context::default(), Timeline::default());
        let mut commands = Vec::new();
        for (number, events) in frames.into_iter().enumerate() {
            let input = RawInput { time: Some(number as f64 * 0.1), events, ..RawInput::default() };
            let mut output = ctx.run_ui(input, |ui| {
                let track = ui.interact(area, ui.scope_id().with("track"), Sense::click_and_drag());
                commands.extend(timeline.seek(&track, Scale { area, visible: whole }, whole));
            });
            output.textures_delta.clear();
        }
        commands
    }

    fn button(x: f32, pressed: bool) -> Event {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
        Event::PointerButton { pos: pos2(x, 10.0), button, pressed, modifiers }
    }

    fn show(second: i64, exact: bool) -> Command {
        Command::Show { time: Ticks::from_seconds(second), exact }
    }

    #[test]
    fn a_click_within_one_frame_goes_there() {
        let moved = Event::PointerMoved(pos2(40.0, 10.0));
        let click = vec![button(40.0, true), button(40.0, false)];
        assert_eq!(seek_commands(vec![vec![], vec![moved], click, vec![]]), [show(40, true)]);
    }

    #[test]
    fn a_drag_shows_keyframes_and_then_the_exact_frame() {
        let to = |x| Event::PointerMoved(pos2(x, 10.0));
        let frames = vec![
            vec![],
            vec![to(40.0)],
            vec![button(40.0, true)],
            vec![to(60.0)],
            vec![button(60.0, false)],
            vec![],
        ];
        assert_eq!(seek_commands(frames), [show(40, false), show(60, false), show(60, true)]);
    }
}
