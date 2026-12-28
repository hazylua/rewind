use std::path::{Path, PathBuf};

use crossbeam_channel::Receiver;
use eframe::egui::{Label, RichText, ScrollArea, Ui};
use rewind_core::placement::{Size, encoded_size};
use rewind_core::settings::{
    CaptureMethod, Codec, FrameRateCap, InvalidSetting, OutputScale, Quality, Settings,
};
use self_egui::widgets::{
    Button, Tone, Variant, checkbox, field, fieldset, notice, segmented, sheet, sheet_foot,
    text_input,
};
use self_egui::{theme, tokens};

use super::ask_for_path;
use super::auto_record::AutoRecord;
use super::updates::UpdateScreen;
use super::uploads::UploadScreen;
use crate::audio::Heard;
use crate::buffer::EncoderInUse;
use crate::capture::{Choice, Target};
use crate::encode::{EncoderKind, VideoFormat};
use crate::messages::message;
use crate::{autostart, buffer, capture, hotkeys};

const NUMBER: f32 = 120.0;
const TEXT: f32 = 280.0;
const PATH: f32 = 420.0;
const FULL_HD: Size = Size { width: 1920, height: 1080 };

pub struct SettingsScreen {
    draft: Draft,
    choosing: Option<(Folder, Receiver<Option<PathBuf>>)>,
    starts: bool,
    assumed: VideoFormat,
    pub problem: Option<String>,
}

#[derive(Clone, Copy)]
enum Folder {
    Buffer,
    Clips,
}

pub struct Situation<'a> {
    pub current: &'a Settings,
    pub captured: Option<VideoFormat>,
    pub encoder: Option<EncoderInUse>,
    pub heard: Option<Heard>,
    pub is_recording: bool,
    pub failed: bool,
}

pub struct Others<'a> {
    pub updates: Option<&'a mut UpdateScreen>,
    pub uploads: Option<&'a mut UploadScreen>,
    pub auto_record: Option<(&'a mut AutoRecord, &'a [Choice])>,
}

#[derive(Clone, Debug, PartialEq)]
struct Draft {
    buffer_seconds: String,
    max_disk_gb: String,
    custom_bitrate_mbps: String,
    keyframe_interval_ms: String,
    hotkey_save_seconds: String,
    buffer_folder: String,
    clips_folder: String,
    rest: Settings,
}

type Problems = Vec<(&'static str, String)>;

impl SettingsScreen {
    pub fn new(current: &Settings) -> Self {
        let starts = autostart::is_on();
        let assumed = VideoFormat { size: FULL_HD, refresh_rate: capture::primary_refresh_rate() };
        Self { draft: Draft::of(current), choosing: None, starts, assumed, problem: None }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        situation: &Situation,
        others: Others,
    ) -> Option<Settings> {
        self.finish_choosing();
        if let Some(problem) = &self.problem
            && notice(ui, Tone::Danger, problem)
        {
            self.problem = None;
        }
        let (settings, problems) = self.draft.read();
        sheet(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let actions = tokens::SIZE_CONTROL_H + 32.0;
            let height = (ui.available_height() - actions).max(0.0);
            ScrollArea::vertical().auto_shrink(false).max_height(height).show(ui, |ui| {
                self.show_buffer(ui, frame, situation, &settings, &problems);
                self.show_video(ui, situation, &problems);
                self.show_sound(ui, situation);
                self.show_clips(ui, frame, &problems);
                if let Some(uploads) = others.uploads {
                    uploads.show_settings(ui);
                }
                if let Some((auto_record, open)) = others.auto_record {
                    self.show_auto_record(ui, auto_record, open);
                }
                self.show_start(ui);
                if let Some(updates) = others.updates {
                    updates.show_settings(ui, &mut self.draft.rest.check_for_updates);
                }
            });
            let valid = problems.is_empty();
            let actions = |ui: &mut Ui| self.show_actions(ui, situation, &settings, valid);
            sheet_foot(ui, actions).then_some(settings)
        })
    }

    fn show_actions(
        &mut self,
        ui: &mut Ui,
        situation: &Situation,
        settings: &Settings,
        valid: bool,
    ) -> bool {
        let changed = self.draft != Draft::of(situation.current);
        let mut apply = false;
        super::viewer::row(ui, |ui| {
            let label = if situation.failed {
                message!("settings.startAgain")
            } else {
                message!("settings.apply")
            };
            let button = Button::new(Variant::Primary, label);
            apply = ui.add_enabled(valid && (changed || situation.failed), button).clicked();
            let undo = Button::new(Variant::Secondary, message!("settings.undo"));
            if ui.add_enabled(changed, undo).clicked() {
                self.draft = Draft::of(situation.current);
            }
            let hint = if !valid {
                message!("settings.correctFirst")
            } else if changed
                && situation.is_recording
                && situation.current.needs_new_buffer(settings)
            {
                message!("settings.startsNewBuffer")
            } else {
                ""
            };
            let muted = theme::colors(ui).text_muted;
            ui.add(Label::new(RichText::new(hint).color(muted)).truncate());
        });
        apply
    }

    fn show_buffer(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        situation: &Situation,
        settings: &Settings,
        problems: &Problems,
    ) {
        let VideoFormat { size, refresh_rate } = situation.captured.unwrap_or(self.assumed);
        let size = encoded_size(size, settings.output_scale);
        let seconds = settings.buffer_seconds;
        let estimate = message!(
            "settings.diskEstimate",
            size = file_size(settings.estimated_bytes(size, refresh_rate)),
            length = format!("{}:{:02}", seconds / 60, seconds % 60),
            width = size.width,
            height = size.height
        );
        let automatic = Settings { max_disk_gb: None, ..settings.clone() };
        let automatic = automatic.max_disk_bytes(size, refresh_rate);
        let draft = &mut self.draft;
        let mut choose = false;
        fieldset(ui, message!("buffer.title"), &estimate, |ui| {
            let name = message!("settings.bufferLength");
            let problem = find(problems, "buffer_seconds");
            number(ui, name, "", problem, &mut draft.buffer_seconds);
            let name = message!("settings.diskLimit");
            let hint = message!("settings.default", value = gigabytes(automatic));
            let problem = find(problems, "max_disk_gb");
            number(ui, name, &hint, problem, &mut draft.max_disk_gb);
            let default = buffer::buffer_folder(&Settings::default());
            let hint = describe_default(default.ok().as_deref());
            choose = folder(ui, message!("settings.bufferFolder"), &hint, &mut draft.buffer_folder);
        });
        if choose {
            self.choose(ui, frame, Folder::Buffer);
        }
    }

    fn show_video(&mut self, ui: &mut Ui, situation: &Situation, problems: &Problems) {
        let draft = &mut self.draft;
        let description = situation.encoder.map(describe_encoder).unwrap_or_default();
        fieldset(ui, message!("settings.video"), &description, |ui| {
            let hint = message!("settings.captureMethodHint");
            field(ui, message!("settings.captureMethod"), hint, None, |ui| {
                let options = [
                    (CaptureMethod::Window, message!("settings.captureWindow")),
                    (CaptureMethod::Game, message!("settings.captureGame")),
                ];
                segmented(ui, &mut draft.rest.capture_method, &options);
            });
            field(ui, message!("settings.quality"), "", None, |ui| {
                let options = [
                    (Quality::Low, message!("settings.qualityLow")),
                    (Quality::Medium, message!("settings.qualityMedium")),
                    (Quality::High, message!("settings.qualityHigh")),
                ];
                segmented(ui, &mut draft.rest.quality, &options);
            });
            let name = message!("settings.bitrate");
            let hint = message!("settings.bitrateHint");
            let problem = find(problems, "custom_bitrate_mbps");
            number(ui, name, hint, problem, &mut draft.custom_bitrate_mbps);
            let hint = message!("settings.codecHint");
            field(ui, message!("settings.codec"), hint, None, |ui| {
                let options = [(Codec::H264, "H.264"), (Codec::Hevc, "HEVC")];
                segmented(ui, &mut draft.rest.codec, &options);
            });
            field(ui, message!("settings.resolution"), "", None, |ui| {
                let options = [
                    (OutputScale::Full, message!("settings.resolutionFull")),
                    (OutputScale::ThreeQuarters, "75%"),
                    (OutputScale::Half, "50%"),
                ];
                segmented(ui, &mut draft.rest.output_scale, &options);
            });
            let hint = message!("settings.frameRateCapHint");
            field(ui, message!("settings.frameRateCap"), hint, None, |ui| {
                let options = [
                    (FrameRateCap::Off, message!("settings.frameRateCapOff")),
                    (FrameRateCap::Fps120, "120"),
                    (FrameRateCap::Fps60, "60"),
                    (FrameRateCap::Fps30, "30"),
                ];
                segmented(ui, &mut draft.rest.frame_rate_cap, &options);
            });
            let name = message!("settings.keyframeInterval");
            let hint = message!("settings.keyframeIntervalHint");
            let problem = find(problems, "keyframe_interval_ms");
            number(ui, name, hint, problem, &mut draft.keyframe_interval_ms);
            checkbox(ui, &mut draft.rest.capture_cursor, message!("settings.recordPointer"));
            if draft.rest.capture_cursor && draft.rest.capture_method == CaptureMethod::Game {
                let text = message!("settings.noPointerInGameCapture");
                ui.label(RichText::new(text).color(theme::colors(ui).text_muted));
            }
            let hint = message!("settings.graphicsAdapterHint");
            field(ui, message!("settings.graphicsAdapter"), hint, None, |ui| {
                let adapter = draft.rest.capture_adapter.get_or_insert_default();
                text_input(ui, message!("settings.graphicsAdapter"), adapter, TEXT, false);
            });
        });
    }

    fn show_sound(&mut self, ui: &mut Ui, situation: &Situation) {
        fieldset(ui, message!("settings.sound"), "", |ui| {
            checkbox(ui, &mut self.draft.rest.audio, message!("settings.recordSound"));
            if situation.heard == Some(Heard::Everything) {
                let text = message!("settings.recordsAllPrograms");
                ui.label(RichText::new(text).color(theme::colors(ui).text_muted));
            }
        });
    }

    fn show_clips(&mut self, ui: &mut Ui, frame: &eframe::Frame, problems: &Problems) {
        let draft = &mut self.draft;
        let mut choose = false;
        fieldset(ui, message!("clips.title"), "", |ui| {
            let problem = find(problems, "save_hotkey");
            let hint = message!("settings.hotkeyHint");
            field(ui, message!("settings.hotkey"), hint, Some(problem), |ui| {
                let keys = &mut draft.rest.save_hotkey;
                text_input(ui, message!("settings.hotkey"), keys, TEXT, !problem.is_empty());
            });
            let name = message!("settings.hotkeySeconds");
            let problem = find(problems, "hotkey_save_seconds");
            number(ui, name, "", problem, &mut draft.hotkey_save_seconds);
            let default = buffer::clips_folder(&Settings::default());
            let hint = describe_default(default.ok().as_deref());
            choose = folder(ui, message!("settings.clipsFolder"), &hint, &mut draft.clips_folder);
        });
        if choose {
            self.choose(ui, frame, Folder::Clips);
        }
    }

    fn show_auto_record(&mut self, ui: &mut Ui, auto_record: &mut AutoRecord, open: &[Choice]) {
        let programs = programs_to_offer(auto_record.programs(), open);
        let hint = message!("autoRecord.hint");
        fieldset(ui, message!("autoRecord.title"), hint, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if programs.is_empty() {
                let text = message!("chooser.noOpenWindows");
                ui.label(RichText::new(text).color(theme::colors(ui).text_muted));
            }
            for program in &programs {
                let mut on = auto_record.includes(program);
                let ticked = ui.push_id(&program.program, |ui| {
                    checkbox(ui, &mut on, &describe_program(program)).changed()
                });
                if ticked.inner
                    && let Err(error) = auto_record.set(program, on)
                {
                    self.problem = Some(message!("autoRecord.notSaved", error = error));
                }
            }
        });
    }

    fn show_start(&mut self, ui: &mut Ui) {
        let description = message!("settings.startHint");
        fieldset(ui, message!("settings.start"), description, |ui| {
            let mut starts = self.starts;
            if checkbox(ui, &mut starts, message!("settings.startWithWindows")).changed() {
                match autostart::set(starts) {
                    Ok(()) => self.starts = starts,
                    Err(error) => {
                        tracing::error!(%error, "can't change whether Windows starts rewind");
                        self.problem =
                            Some(message!("settings.startWithWindowsFailed", error = error));
                    }
                }
            }
        });
    }

    fn choose(&mut self, ui: &Ui, frame: &eframe::Frame, which: Folder) {
        if self.choosing.is_some() {
            return;
        }
        let dialog = rfd::FileDialog::new()
            .set_title(message!("settings.chooseFolderDialog"))
            .set_parent(frame);
        self.choosing = ask_for_path(ui.ctx(), move || dialog.pick_folder())
            .inspect_err(|error| tracing::error!(%error, "can't open the dialog"))
            .ok()
            .map(|answer| (which, answer));
    }

    fn finish_choosing(&mut self) {
        let Some((which, answer)) = &self.choosing else { return };
        let Ok(answer) = answer.try_recv() else { return };
        if let Some(path) = answer {
            let path = path.to_string_lossy().into_owned();
            match which {
                Folder::Buffer => self.draft.buffer_folder = path,
                Folder::Clips => self.draft.clips_folder = path,
            }
        }
        self.choosing = None;
    }
}

impl Draft {
    fn of(settings: &Settings) -> Self {
        let number = |value: Option<u32>| value.map(|value| value.to_string()).unwrap_or_default();
        let path = |path: &Option<PathBuf>| {
            path.as_ref().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let adapter = settings.capture_adapter.clone().unwrap_or_default();
        Self {
            buffer_seconds: settings.buffer_seconds.to_string(),
            max_disk_gb: number(settings.max_disk_gb),
            custom_bitrate_mbps: number(settings.custom_bitrate_mbps),
            keyframe_interval_ms: settings.keyframe_interval_ms.to_string(),
            hotkey_save_seconds: settings.hotkey_save_seconds.to_string(),
            buffer_folder: path(&settings.buffer_folder),
            clips_folder: path(&settings.clips_folder),
            rest: Settings { capture_adapter: Some(adapter), ..settings.clone() },
        }
    }

    fn read(&self) -> (Settings, Problems) {
        let mut problems = Problems::new();
        let mut number = |name, text: &str| {
            let read = text.trim().parse::<u32>();
            if read.is_err() {
                problems.push((name, message!("settings.notWholeNumber").to_owned()));
            }
            read.ok()
        };
        let mut settings = self.rest.clone();
        for (name, text, target) in [
            ("buffer_seconds", &self.buffer_seconds, &mut settings.buffer_seconds),
            (
                "keyframe_interval_ms",
                &self.keyframe_interval_ms,
                &mut settings.keyframe_interval_ms,
            ),
            ("hotkey_save_seconds", &self.hotkey_save_seconds, &mut settings.hotkey_save_seconds),
        ] {
            *target = number(name, text).unwrap_or(*target);
        }
        let mut optional = |name, text: &str| match text.trim() {
            "" => None,
            text => number(name, text),
        };
        settings.max_disk_gb = optional("max_disk_gb", &self.max_disk_gb);
        settings.custom_bitrate_mbps = optional("custom_bitrate_mbps", &self.custom_bitrate_mbps);
        let path =
            |text: &str| Some(text.trim()).filter(|text| !text.is_empty()).map(PathBuf::from);
        settings.buffer_folder = path(&self.buffer_folder);
        settings.clips_folder = path(&self.clips_folder);
        settings.capture_adapter = settings
            .capture_adapter
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());

        for problem in settings.problems() {
            let name = problem.name();
            let text = match problem {
                InvalidSetting::OutOfRange { min, max, .. } => {
                    message!("settings.outOfRange", min = min, max = max)
                }
                InvalidSetting::Empty { .. } => message!("settings.empty").to_owned(),
            };
            problems.push((name, text));
        }
        if !settings.save_hotkey.trim().is_empty() && !hotkeys::is_valid(&settings.save_hotkey) {
            let text = message!("settings.notHotkey");
            problems.push(("save_hotkey", text.to_owned()));
        }
        (settings, problems)
    }
}

fn programs_to_offer(chosen: &[Target], open: &[Choice]) -> Vec<Target> {
    let mut programs = chosen.to_vec();
    for Choice { target, .. } in open {
        let is_listed = programs.iter().any(|known| known.program == target.program);
        if target.program.is_some() && !is_listed {
            programs.push(target.clone());
        }
    }
    programs.sort_by_key(|target| target.program.as_ref().map(|program| program.to_lowercase()));
    programs
}

fn describe_program(target: &Target) -> String {
    const LONGEST: usize = 48;
    let program = target.program.as_deref().unwrap_or_default();
    if target.title.chars().count() <= LONGEST {
        return format!("{} ({program})", target.title);
    }
    let start: String = target.title.chars().take(LONGEST - 1).collect();
    format!("{}\u{2026} ({program})", start.trim_end())
}

fn describe_encoder(encoder: EncoderInUse) -> String {
    match encoder.kind {
        EncoderKind::MediaFoundation => {
            message!("settings.encodedOnProcessor", name = encoder.name)
        }
        _ => String::new(),
    }
}

fn find<'a>(problems: &'a Problems, setting: &str) -> &'a str {
    problems.iter().find(|(name, _)| *name == setting).map_or("", |(_, problem)| problem)
}

fn number(ui: &mut Ui, name: &str, hint: &str, problem: &str, text: &mut String) {
    field(ui, name, hint, Some(problem), |ui| {
        text_input(ui, name, text, NUMBER, !problem.is_empty());
    });
}

fn folder(ui: &mut Ui, name: &str, hint: &str, text: &mut String) -> bool {
    field(ui, name, hint, None, |ui| {
        ui.horizontal(|ui| {
            text_input(ui, name, text, PATH.min(ui.available_width() - 130.0), false);
            ui.add(Button::new(Variant::Secondary, message!("settings.chooseFolder"))).clicked()
        })
        .inner
    })
}

fn describe_default(folder: Option<&Path>) -> String {
    folder.map(|folder| message!("settings.default", value = folder.display())).unwrap_or_default()
}

fn gigabytes(bytes: u64) -> String {
    let gigabytes = bytes as f64 / 1e9;
    let size = if gigabytes < 1.0 { format!("{gigabytes:.2}") } else { format!("{gigabytes:.1}") };
    message!("settings.gigabytes", size = size)
}

fn file_size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 1000.0 {
        message!("settings.megabytes", size = format!("{megabytes:.0}"))
    } else {
        message!("settings.gigabytes", size = format!("{:.1}", megabytes / 1000.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_every_setting() {
        let changed = Settings {
            buffer_seconds: 90,
            max_disk_gb: Some(3),
            custom_bitrate_mbps: Some(20),
            clips_folder: Some(PathBuf::from(r"D:\Clips")),
            capture_adapter: Some("Radeon".to_owned()),
            quality: Quality::Low,
            ..Settings::default()
        };
        for settings in [Settings::default(), changed] {
            assert_eq!(Draft::of(&settings).read(), (settings, Problems::new()));
        }
    }

    #[test]
    fn says_what_is_wrong_beside_each_setting() {
        let mut draft = Draft::of(&Settings::default());
        draft.buffer_seconds = "10".to_owned();
        draft.max_disk_gb = "lots".to_owned();
        draft.rest.save_hotkey = "Ctrl+Nonsense".to_owned();
        let (_, problems) = draft.read();
        assert_eq!(problems.len(), 3);
        assert!(find(&problems, "buffer_seconds").contains("30 to 1800"));
        assert!(find(&problems, "max_disk_gb").contains("whole number"));
        assert!(find(&problems, "save_hotkey").contains("hotkey"));
        assert_eq!(find(&problems, "keyframe_interval_ms"), "");
    }

    #[test]
    fn an_empty_hotkey_is_one_problem() {
        let mut draft = Draft::of(&Settings::default());
        draft.rest.save_hotkey.clear();
        assert_eq!(draft.read().1.len(), 1);
    }
}
