//! Marks a part of the buffer and exports it.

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
use crate::review::{Command, Review, Screen};

#[derive(Default)]
pub struct Marks {
    pub selection: Selection,
    cut: Cut,
    /// What the review thread was told to keep.
    kept: Option<Span>,
    asking: Option<Asking>,
}

/// The dialog for the file name is open.
struct Asking {
    range: Span,
    cut: Cut,
    /// Receives nothing if the dialog is cancelled.
    answer: Receiver<Option<PathBuf>>,
}

impl Marks {
    /// The row under the timeline, and the I and O keys.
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
                let start = Button::new(Variant::Secondary, "Mark start");
                first |= ui.add(start).on_hover_text("The first frame of a clip ( I )").clicked();
                let end = Button::new(Variant::Secondary, "Mark end");
                last |= ui.add(end).on_hover_text("The last frame of a clip ( O )").clicked();
            });
            // The frame on screen, which is what someone marks, and not the playhead
            // that may be a little further on.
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
                (Some(first), _) => format!("From {}. Now mark the end.", timecode(first)),
                (_, Some(last)) => format!("Until {}. Now mark the start.", timecode(last)),
                _ => "Mark the start and the end of a clip to export it.".to_owned(),
            };
            if !self.selection.is_empty() {
                self.clear_button(ui);
            }
            ui.add(Label::new(quiet(hint)).truncate());
            return;
        };
        let export = Button::new(Variant::Secondary, "Export");
        let is_free = self.asking.is_none();
        if ui.add_enabled(is_free, export).on_hover_text("Saves an MP4").clicked() {
            self.ask(ui, frame, span, clips_folder, &view.status().title);
        }
        self.clear_button(ui);
        segmented(ui, &mut self.cut, &[(Cut::Fast, "Fast"), (Cut::Exact, "Exact")]);
        ui.label(RichText::new(seconds(span)).monospace());
        if self.cut == Cut::Exact {
            let text = "The file has exactly these frames";
            ui.add(Label::new(quiet(text.to_owned())).truncate())
                .on_hover_text("The start is encoded again unless it's a keyframe");
            return;
        }
        // Copying without encoding again can only start at a keyframe.
        let copied = snap_outward(segments.iter().map(|segment| &**segment), span.start, span.end);
        if let Some(copied) = copied {
            let copied = Span { start: copied.start, end: copied.end };
            let (start, end) = (timecode(copied.start), timecode(copied.end));
            let text = format!("The file has {}: {start} to {end}", seconds(copied));
            ui.add(Label::new(quiet(text)).truncate())
                .on_hover_text("Starts and ends at keyframes, so it can be a little longer");
        }
    }

    fn clear_button(&mut self, ui: &mut Ui) {
        if ui.add(Button::new(Variant::Ghost, "Clear")).clicked() {
            self.selection = Selection::default();
        }
    }

    fn ask(&mut self, ui: &Ui, frame: &eframe::Frame, range: Span, folder: &Path, title: &str) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export clip")
            .set_parent(frame)
            .add_filter("MP4 video", &["mp4"])
            .set_file_name(format!("{}.mp4", clip_name(title)));
        // The dialog shows its own default if the folder doesn't exist yet.
        if folder.is_dir() || std::fs::create_dir_all(folder).is_ok() {
            dialog = dialog.set_directory(folder);
        }
        match ask_for_path(ui.ctx(), move || dialog.save_file()) {
            Ok(answer) => self.asking = Some(Asking { range, cut: self.cut, answer }),
            Err(error) => tracing::error!(%error, "can't open the dialog"),
        }
    }

    /// Exports once the dialog has been answered, whatever the window shows by then.
    pub fn finish_asking(&mut self, view: &BufferView) {
        let Some(asking) = &self.asking else { return };
        let Ok(answer) = asking.answer.try_recv() else { return };
        let (range, cut) = (asking.range, asking.cut);
        self.asking = None;
        if let Some(path) = answer
            && !view.export((range.start, range.end), cut, path)
        {
            view.add_problem("The clip wasn't exported: the buffer is busy. Try again.".into());
        }
    }

    /// Has the selection kept in the buffer, also while the dialog is open.
    pub fn keep(&mut self, segments: &Segments, review: &Review) {
        let asked = self.asking.as_ref().map(|asking| asking.range);
        let kept = asked.or_else(|| self.selection.span(segments));
        if kept != self.kept {
            self.kept = kept;
            review.send(Command::Keep(kept));
        }
    }

    /// The picture's own time at `time`, for a mark that is dragged there.
    pub fn frame_time(segments: &Segments, time: Ticks) -> Option<Ticks> {
        let place = timeline::picture_at(segments, timeline::frame_at(segments, time)?);
        Some(segments[place.segment].index.frames[place.frame].at)
    }
}

fn seconds(span: Span) -> String {
    format!("{:.2} s", span.length().as_millis_f64() / 1000.0)
}
