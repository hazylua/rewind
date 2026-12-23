use std::collections::BTreeMap;
use std::sync::Arc;

use eframe::egui::{
    Align2, Color32, CursorIcon, Key, Modifiers, Painter, PointerButton, Rect, Response, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::selection::Selection;
use rewind_core::time::Ticks;
use rewind_core::timeline::{Span, Thumb, TimelineView, gaps, recorded, ruler_label, ruler_step};
use self_egui::widgets::hatch;
use self_egui::{theme, tokens};

use super::selection::Marks;
use super::viewer::to_image;
use crate::buffer::{Run, Segments};
use crate::messages::message;
use crate::review::{Command, Playback, Review, Screen};

const RULER: f32 = 20.0;
const STRIP: f32 = 56.0;
const SCROLLBAR: f32 = 16.0;
const GAP: f32 = 6.0;
const SHORTEST_THUMB: f32 = 40.0;
const LABEL: f32 = 72.0;
const INSET: f32 = 1.0;
const GRIP: f32 = 10.0;
const BETWEEN_THUMBNAILS: f32 = 3.0;
const SEGMENT: Ticks = Ticks::from_seconds(2);
const WHEEL: f32 = 2.0;
const KEY_ZOOM: f64 = 1.5;
const KEY_SCROLL: f64 = 0.8;
const KEY_JUMP: Ticks = Ticks::from_seconds(1);
const LONGEST_FRAME: f64 = 0.1;
const FAR_OUTSIDE: f64 = 1e5;
const HOURS_AND_MINUTES: usize = "18:05".len();

pub struct Timeline {
    view: TimelineView,
    can_go_live: bool,
    fits_thumbnails: bool,
    before: Option<(Ticks, Playback)>,
    grabbed: Option<Grabbed>,
    thumbnails: BTreeMap<SegmentId, TextureHandle>,
    dragged_to: Option<Ticks>,
    handle_at: Option<Ticks>,
}

struct Grabbed {
    at: f64,
    start: Ticks,
}

#[derive(Clone, Copy)]
struct Scale {
    area: Rect,
    visible: Span,
}

impl Scale {
    fn x(&self, time: Ticks) -> f32 {
        let across = f64::from(self.area.width()) * self.visible.fraction(time);
        self.area.left() + across.clamp(-FAR_OUTSIDE, FAR_OUTSIDE) as f32
    }

    fn time(&self, x: f32) -> Ticks {
        self.visible.at(f64::from((x - self.area.left()) / self.area.width()))
    }

    fn duration(&self, points: f32) -> Ticks {
        self.time(self.area.left() + points) - self.visible.start
    }
}

impl Timeline {
    pub fn of_buffer() -> Self {
        Self::new(TimelineView::close_up(), true)
    }

    pub fn of_clip() -> Self {
        Self::new(TimelineView::of_everything(), false)
    }

    fn new(view: TimelineView, can_go_live: bool) -> Self {
        Self {
            view,
            can_go_live,
            fits_thumbnails: can_go_live,
            before: None,
            grabbed: None,
            thumbnails: BTreeMap::new(),
            dragged_to: None,
            handle_at: None,
        }
    }

    pub fn follows_newest(&self) -> bool {
        self.view.follows_newest()
    }

    pub fn follow_newest(&mut self) {
        self.view.follow_newest();
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        segments: &Segments,
        runs: &[Run],
        screen: &Screen,
        review: &Review,
        selection: Option<&mut Selection>,
    ) {
        let size = vec2(ui.available_width(), SCROLLBAR + GAP + RULER + STRIP);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let scrollbar = Rect::from_min_size(area.min, vec2(size.x, SCROLLBAR));
        let below = scrollbar.left_bottom() + vec2(0.0, GAP);
        let ruler = Rect::from_min_size(below, vec2(size.x, RULER));
        let strip = Rect::from_min_size(ruler.left_bottom(), vec2(size.x, STRIP));
        let colors = theme::colors(ui);
        let frame = Stroke::new(1.0, colors.border);
        ui.painter().rect(strip, 0.0, colors.bg, frame, StrokeKind::Inside);
        let Some(whole) = recorded(segments) else { return };

        let track =
            ui.interact(ruler.union(strip), ui.scope_id().with("track"), Sense::click_and_drag());
        if self.fits_thumbnails {
            self.view.set_length(self.fitting_length(strip.width()));
        }
        self.keep_up(whole, screen);
        self.navigate(ui, &track, area, whole);
        for command in self.use_keys(ui, whole, screen.position) {
            review.send(command);
        }
        self.scroll(ui, scrollbar, whole, screen.position);
        if screen.playback == Playback::Live && self.view.is_at_newest(whole) {
            self.view.follow_newest();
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
        let position = self.dragged_to.or(self.handle_at).unwrap_or(screen.position);
        draw_playhead(ui, &painter, ruler, strip, scale.x(position));
        track.on_hover_cursor(CursorIcon::PointingHand);
    }

    fn fitting_length(&self, width: f32) -> Ticks {
        let aspect =
            self.thumbnails.values().next().map_or(16.0 / 9.0, TextureHandle::aspect_ratio);
        let slot = (STRIP - 2.0 * INSET) * aspect + BETWEEN_THUMBNAILS;
        Ticks((SEGMENT.0 as f64 * f64::from(width / slot)) as i64)
    }

    fn keep_up(&mut self, whole: Span, screen: &Screen) {
        let before = self.before.replace((screen.position, screen.playback));
        if screen.playback == Playback::Live {
            if before.is_none_or(|(_, playback)| playback != Playback::Live) {
                self.view.follow_newest();
            }
            return;
        }
        if self.view.follows_newest() {
            self.view.hold(whole);
        }
        let Some((position, playback)) = before else { return };
        let is_dragging = self.dragged_to.is_some() || self.handle_at.is_some();
        if position == screen.position || playback == Playback::Live || is_dragging {
            return;
        }
        let visible = self.view.visible(whole);
        let was_visible = visible.start <= position && position <= visible.end;
        if was_visible || screen.playback == Playback::Paused {
            self.view.reveal(whole, screen.position);
        }
    }

    fn navigate(&mut self, ui: &Ui, track: &Response, area: Rect, whole: Span) {
        let scale = Scale { area: track.rect, visible: self.view.visible(whole) };
        if let Some(pointer) = ui.ctx().pointer_hover_pos()
            && ui.rect_contains_pointer(area)
        {
            let (scrolled, zoomed) =
                ui.input(|input| (input.smooth_scroll_delta(), input.zoom_delta()));
            if zoomed != 1.0 {
                self.zoom(whole, f64::from(zoomed), scale.time(pointer.x));
            } else if scrolled != Vec2::ZERO {
                self.view.pan(whole, scale.duration(-scrolled.x - scrolled.y * WHEEL));
            }
        }
        let is_pulled =
            track.dragged_by(PointerButton::Middle) || track.dragged_by(PointerButton::Secondary);
        if is_pulled && track.drag_delta().x != 0.0 {
            self.view.pan(whole, scale.duration(-track.drag_delta().x));
        }
    }

    fn zoom(&mut self, whole: Span, factor: f64, around: Ticks) {
        self.fits_thumbnails = false;
        self.view.zoom(whole, factor, around);
    }

    fn use_keys(&mut self, ui: &Ui, whole: Span, position: Ticks) -> Vec<Command> {
        let is_used_elsewhere = ui.memory(|memory| memory.focused().is_some());
        if is_used_elsewhere || !ui.is_enabled() {
            return Vec::new();
        }
        let mut commands = Vec::new();
        let mut show = |time: Ticks| {
            let time = Ticks(time.0.clamp(whole.start.0, whole.end.0));
            self.view.reveal(whole, time);
            commands.push(Command::Show { time, exact: true });
        };
        let count = |modifiers, key| {
            ui.input_mut(|input| input.count_and_consume_key(modifiers, key)) as i64
        };
        let jumps =
            count(Modifiers::SHIFT, Key::ArrowRight) - count(Modifiers::SHIFT, Key::ArrowLeft);
        if jumps != 0 {
            show(position + Ticks(KEY_JUMP.0 * jumps));
        }
        if count(Modifiers::NONE, Key::Home) > 0 {
            show(whole.start);
        }
        if count(Modifiers::NONE, Key::End) > 0 {
            if self.can_go_live {
                self.view.follow_newest();
                commands.push(Command::Live);
            } else {
                show(whole.end);
            }
        }

        let visible = self.view.visible(whole);
        let (scrolling, seconds) = ui.input(|input| {
            let direction = f64::from(input.key_down(Key::ArrowRight))
                - f64::from(input.key_down(Key::ArrowLeft));
            let is_plain = input.modifiers.is_none();
            (if is_plain { direction } else { 0.0 }, f64::from(input.stable_dt).min(LONGEST_FRAME))
        });
        if scrolling != 0.0 {
            let by = visible.at(scrolling * KEY_SCROLL * seconds) - visible.start;
            self.view.pan(whole, by);
            ui.ctx().request_repaint();
        }
        let zooms = count(Modifiers::NONE, Key::Plus) + count(Modifiers::NONE, Key::Equals)
            - count(Modifiers::NONE, Key::Minus);
        if zooms != 0 {
            let is_in_view = visible.start <= position && position <= visible.end;
            let around = if is_in_view { position } else { visible.at(0.5) };
            self.zoom(whole, KEY_ZOOM.powi(zooms as i32), around);
        }
        commands
    }

    fn scroll(&mut self, ui: &Ui, area: Rect, whole: Span, position: Ticks) {
        let width = f64::from(area.width());
        let shortest = (f64::from(SHORTEST_THUMB) / width).min(1.0);
        let bar = ui.interact(area, ui.scope_id().with("scrollbar"), Sense::click_and_drag());
        let is_held =
            bar.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_down());
        if let Some(pointer) = bar.interact_pointer_pos().filter(|_| is_held) {
            let visible = self.view.visible(whole);
            let thumb = Thumb::new(whole, visible, shortest);
            let at = f64::from(pointer.x - area.left()) / width;
            let is_on_thumb = (thumb.start..=thumb.start + thumb.length).contains(&at);
            if self.grabbed.is_none() && !is_on_thumb {
                let middle = thumb.start + thumb.length / 2.0;
                self.view.pan(whole, thumb.moved_by(whole, visible, at - middle));
            }
            let start = self.view.visible(whole).start;
            let grabbed = self.grabbed.get_or_insert(Grabbed { at, start });
            let by = thumb.moved_by(whole, visible, at - grabbed.at);
            self.view.move_to(whole, grabbed.start + by);
        } else {
            self.grabbed = None;
        }

        let colors = theme::colors(ui);
        let radius = tokens::SIZE_RADIUS_CTL;
        let hairline = Stroke::new(1.0, colors.border);
        ui.painter().rect(area, radius, colors.surface_2, hairline, StrokeKind::Inside);
        let thumb = Thumb::new(whole, self.view.visible(whole), shortest);
        let left = area.left() + (thumb.start * width) as f32;
        let size = vec2((thumb.length * width) as f32, area.height());
        let color = if is_held || bar.hovered() { colors.text_muted } else { colors.border_strong };
        ui.painter().rect_filled(Rect::from_min_size(pos2(left, area.top()), size), radius, color);
        let across = whole.fraction(position).clamp(0.0, 1.0) * (width - 2.0);
        let mark = Rect::from_min_size(
            pos2(area.left() + across as f32, area.top()),
            vec2(2.0, area.height()),
        );
        ui.painter().rect_filled(mark, 0.0, colors.accent);
        bar.widget_info(|| {
            let percent = 100.0 * thumb.start / (1.0 - thumb.length).max(f64::EPSILON);
            WidgetInfo::slider(ui.is_enabled(), percent, message!("timeline.scrollbar"))
        });
    }

    fn seek(&mut self, track: &Response, scale: Scale, whole: Span) -> Option<Command> {
        let earliest = scale.visible.start.max(whole.start);
        let latest = scale.visible.end.min(whole.end).max(earliest);
        let pointer = track
            .interact_pointer_pos()
            .map(|pointer| Ticks(scale.time(pointer.x).0.clamp(earliest.0, latest.0)));
        let held = track.is_pointer_button_down_on()
            && track.ctx.input(|input| input.pointer.primary_down());
        if held {
            let time = pointer.filter(|time| self.dragged_to != Some(*time))?;
            self.dragged_to = Some(time);
            self.view.hold(whole);
            return Some(Command::Show { time, exact: false });
        }
        let last = self.dragged_to.take();
        let released = last.is_some() || track.clicked_by(PointerButton::Primary);
        let time = pointer.or(last).filter(|_| released)?;
        Some(Command::Show { time, exact: true })
    }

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
            let left = scale.x(start);
            let recorded_until = connected_end(&segments[position..], scale.time(left + width));
            let right = (left + width).min(scale.x(recorded_until));
            let shown = Rect::from_min_max(pos2(left, strip.top()), pos2(right, strip.bottom()));
            let part = Rect::from_min_max(pos2(0.0, 0.0), pos2((right - left) / width, 1.0));
            painter.image(texture.id(), shown, part, Color32::WHITE);
        }
        let deleted = segments.first().map(|first| Span {
            start: scale.visible.start.min(first.index.start),
            end: first.index.start,
        });
        for gap in deleted.into_iter().chain(gaps(segments)) {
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

fn thumbnails_apart(segment: &Segment, width: f32, scale: Scale) -> u64 {
    let length = scale.x(segment.index.start + SEGMENT) - scale.x(segment.index.start);
    ((width / length.max(0.01)).ceil() as u64).next_power_of_two()
}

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
    let font = theme::sans(tokens::SIZE_TYPE_META);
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
        let (from, to) = if is_first { (x, x + 5.0) } else { (x - 5.0, x) };
        for y in [strip.top(), strip.bottom() - 2.0] {
            let arm = Rect::from_min_max(pos2(from, y), pos2(to, y + 2.0));
            painter.rect_filled(arm, 0.0, colors.accent);
        }
    }
}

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
        let time = run.started.time.get(..HOURS_AND_MINUTES).unwrap_or(&run.started.time);
        for text in [format!("{} {time}", run.started.date), time.to_owned()] {
            let font = theme::sans(tokens::SIZE_TYPE_META);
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

    fn seek_commands(frames: Vec<Vec<Event>>) -> Vec<Command> {
        let area = Rect::from_min_max(Pos2::ZERO, pos2(128.0, 20.0));
        let whole = Span { start: Ticks(0), end: Ticks::from_seconds(128) };
        let (ctx, mut timeline) = (Context::default(), Timeline::of_clip());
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

    fn press_keys(timeline: &mut Timeline, keys: &[(Key, Modifiers)]) -> Vec<Command> {
        let whole = Span { start: Ticks(0), end: Ticks::from_seconds(128) };
        let ctx = Context::default();
        let mut commands = Vec::new();
        for (number, (key, modifiers)) in keys.iter().enumerate() {
            let press = Event::Key {
                key: *key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: *modifiers,
            };
            let events = vec![Event::ModifiersChanged(*modifiers), press];
            let input = RawInput { time: Some(number as f64 * 0.1), events, ..RawInput::default() };
            let mut output = ctx.run_ui(input, |ui| {
                commands.extend(timeline.use_keys(ui, whole, Ticks::from_seconds(120)));
            });
            output.textures_delta.clear();
        }
        commands
    }

    #[test]
    fn keys_jump_and_bring_the_moment_into_view() {
        let whole = Span { start: Ticks(0), end: Ticks::from_seconds(128) };
        let mut timeline = Timeline::of_buffer();
        let keys = [(Key::ArrowLeft, Modifiers::SHIFT), (Key::Home, Modifiers::NONE)];
        assert_eq!(press_keys(&mut timeline, &keys), [show(119, true), show(0, true)]);
        assert_eq!(timeline.view.visible(whole).start, Ticks(0));
        let end = [(Key::End, Modifiers::NONE)];
        assert_eq!(press_keys(&mut timeline, &end), [Command::Live]);
        assert!(timeline.follows_newest());
        assert_eq!(press_keys(&mut Timeline::of_clip(), &end), [show(128, true)]);
    }

    #[test]
    fn an_arrow_scrolls_without_moving_the_picture() {
        let whole = Span { start: Ticks(0), end: Ticks::from_seconds(128) };
        let mut timeline = Timeline::of_buffer();
        let before = timeline.view.visible(whole).start;
        assert_eq!(press_keys(&mut timeline, &[(Key::ArrowLeft, Modifiers::NONE)]), []);
        assert!(timeline.view.visible(whole).start < before && !timeline.follows_newest());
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
