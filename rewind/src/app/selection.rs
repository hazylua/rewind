use std::path::{Path, PathBuf};

use crossbeam_channel::Receiver;
use eframe::egui::{Key, Label, Modifiers, RichText, Ui};
use rewind_core::selection::Selection;
use rewind_core::snap::snap_outward;
use rewind_core::time::Ticks;
use rewind_core::timeline::{self, Span, timecode};
use self_egui::theme;
use self_egui::widgets::{Button, Variant, segmented};

use super::ask_for_path;
use super::viewer::row;
use crate::buffer::{BufferView, Cut, Segments, clip_name};
use crate::messages::message;
use crate::review::{Command, Review, Screen};

#[derive(Default)]
pub struct Marks {
    pub selection: Selection,
    cut: Cut,
    kept: Option<Span>,
    asking: Option<Asking>,
}

struct Asking {
    range: Span,
    cut: Cut,
    answer: Receiver<Option<PathBuf>>,
}

impl Marks {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        segments: &Segments,
        screen: &Screen,
        clips_folder: &Path,
        view: &BufferView,
    ) {
        self.selection.limit_to(segments);
        let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        let (mut first, mut last) = (pressed(Key::I), pressed(Key::O));

        row(ui, |ui| {
            ui.add_enabled_ui(!segments.is_empty(), |ui| {
                let start = Button::new(Variant::Secondary, message!("selection.markStart"));
                first |= ui.add(start).on_hover_text(message!("selection.markStartHint")).clicked();
                let end = Button::new(Variant::Secondary, message!("selection.markEnd"));
                last |= ui.add(end).on_hover_text(message!("selection.markEndHint")).clicked();
            });
            if let Some(at) = screen.picture.as_ref().map(|picture| picture.at) {
                if first {
                    self.selection.mark_first(at);
                }
                if last {
                    self.selection.mark_last(at);
                }
            }
            self.show_range(ui, frame, segments, clips_folder, view);
        });
    }

    fn show_range(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        segments: &Segments,
        clips_folder: &Path,
        view: &BufferView,
    ) {
        let muted = theme::colors(ui).text_muted;
        let quiet = |text: String| RichText::new(text).color(muted);
        let Some(span) = self.selection.span(segments) else {
            let hint = match (self.selection.first(), self.selection.last()) {
                (Some(first), _) => message!("selection.missingEnd", start = timecode(first)),
                (_, Some(last)) => message!("selection.missingStart", end = timecode(last)),
                _ => message!("selection.missingBoth").to_owned(),
            };
            if !self.selection.is_empty() {
                self.clear_button(ui);
            }
            ui.add(Label::new(quiet(hint)).truncate());
            return;
        };
        let export = Button::new(Variant::Secondary, message!("selection.export"));
        let is_free = self.asking.is_none();
        if ui.add_enabled(is_free, export).on_hover_text(message!("selection.exportHint")).clicked()
        {
            self.ask(ui, frame, span, clips_folder, &view.status().title);
        }
        self.clear_button(ui);
        segmented(
            ui,
            &mut self.cut,
            &[(Cut::Fast, message!("selection.fast")), (Cut::Exact, message!("selection.exact"))],
        );
        ui.label(seconds(span));
        let written = match self.cut {
            Cut::Exact => Some(span),
            Cut::Fast => {
                snap_outward(segments.iter().map(|segment| &**segment), span.start, span.end)
                    .map(|copied| Span { start: copied.start, end: copied.end })
            }
        };
        if let Some(written) = written {
            let (start, end) = (timecode(written.start), timecode(written.end));
            let length = seconds(written);
            let text = message!("selection.fileRange", length = length, start = start, end = end);
            ui.add(Label::new(quiet(text)).truncate());
        }
    }

    fn clear_button(&mut self, ui: &mut Ui) {
        if ui.add(Button::new(Variant::Ghost, message!("selection.clear"))).clicked() {
            self.selection = Selection::default();
        }
    }

    fn ask(&mut self, ui: &Ui, frame: &eframe::Frame, range: Span, folder: &Path, title: &str) {
        let mut dialog = rfd::FileDialog::new()
            .set_title(message!("selection.exportDialog"))
            .set_parent(frame)
            .add_filter(message!("selection.fileType"), &["mp4"])
            .set_file_name(format!("{}.mp4", clip_name(title)));
        if folder.is_dir() || std::fs::create_dir_all(folder).is_ok() {
            dialog = dialog.set_directory(folder);
        }
        match ask_for_path(ui.ctx(), move || dialog.save_file()) {
            Ok(answer) => self.asking = Some(Asking { range, cut: self.cut, answer }),
            Err(error) => tracing::error!(%error, "can't open the dialog"),
        }
    }

    pub fn finish_asking(&mut self, view: &BufferView) {
        let Some(asking) = &self.asking else { return };
        let Ok(answer) = asking.answer.try_recv() else { return };
        let (range, cut) = (asking.range, asking.cut);
        self.asking = None;
        if let Some(path) = answer
            && !view.export((range.start, range.end), cut, path)
        {
            let problem = if view.takes_requests() {
                message!("clips.notExportedBusy")
            } else {
                message!("clips.notExportedStopped")
            };
            view.add_problem(problem.to_owned());
        }
    }

    pub fn keep(&mut self, segments: &Segments, review: &Review) {
        let asked = self.asking.as_ref().map(|asking| asking.range);
        let kept = asked.or_else(|| self.selection.span(segments));
        if kept != self.kept {
            self.kept = kept;
            review.send(Command::Keep(kept));
        }
    }

    pub fn frames_from_start(&self, segments: &Segments, screen: &Screen) -> Option<i64> {
        let place = timeline::frame_at(segments, self.selection.first()?)?;
        let start = segments[place.segment].index.frames[place.frame].number;
        Some(screen.picture.as_ref()?.number as i64 - start as i64)
    }

    pub fn frame_time(segments: &Segments, time: Ticks) -> Option<Ticks> {
        let place = timeline::picture_at(segments, timeline::frame_at(segments, time)?);
        Some(segments[place.segment].index.frames[place.frame].at)
    }
}

fn seconds(span: Span) -> String {
    let seconds = format!("{:.2}", span.length().as_millis_f64() / 1000.0);
    message!("selection.length", seconds = seconds)
}
