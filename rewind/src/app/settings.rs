//! The settings screen. Changes are typed into a draft, and apply together.

use std::path::{Path, PathBuf};

use crossbeam_channel::Receiver;
use eframe::egui::{Label, RichText, ScrollArea, Ui};
use rewind_core::placement::{Size, encoded_size};
use rewind_core::settings::{Codec, FrameRateCap, InvalidSetting, OutputScale, Quality, Settings};
use self_egui::widgets::{
    Button, Tone, Variant, checkbox, field, fieldset, notice, segmented, text_input,
};
use self_egui::{theme, tokens};

use super::ask_for_path;
use crate::audio::Heard;
use crate::buffer::EncoderInUse;
use crate::encode::{EncoderKind, HandOff};
use crate::{autostart, buffer, hotkeys};

/// How wide the form gets.
const WIDTH: f32 = 560.0;
const NUMBER: f32 = 120.0;
const TEXT: f32 = 280.0;
const PATH: f32 = 420.0;
/// Assumed until the window's size is known.
const FULL_HD: Size = Size { width: 1920, height: 1080 };

pub struct SettingsScreen {
    draft: Draft,
    choosing: Option<(Folder, Receiver<Option<PathBuf>>)>,
    /// Whether Windows starts rewind.
    starts: bool,
    /// Shown above the form until it's closed.
    pub problem: Option<String>,
}

#[derive(Clone, Copy)]
enum Folder {
    Buffer,
    Clips,
}

/// What the screen has to know about the recorder.
pub struct Situation<'a> {
    pub current: &'a Settings,
    pub captured: Option<Size>,
    pub encoder: Option<EncoderInUse>,
    pub heard: Option<Heard>,
    /// Recording ended because of an error, and can be started again.
    pub failed: bool,
}

/// The settings as they are typed. Empty text means the default where there is one.
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    buffer_seconds: String,
    max_disk_gb: String,
    custom_bitrate_mbps: String,
    keyframe_interval_ms: String,
    hotkey_save_seconds: String,
    buffer_folder: String,
    clips_folder: String,
    /// The settings that can't be typed wrong, and those this screen doesn't show.
    rest: Settings,
}

/// The name of a setting and what is wrong with it.
type Problems = Vec<(&'static str, String)>;

impl SettingsScreen {
    pub fn new(current: &Settings) -> Self {
        let starts = autostart::is_on();
        Self { draft: Draft::of(current), choosing: None, starts, problem: None }
    }

    /// Returns the new settings once they should apply.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        situation: &Situation,
    ) -> Option<Settings> {
        self.finish_choosing();
        if let Some(problem) = &self.problem
            && notice(ui, Tone::Danger, problem)
        {
            self.problem = None;
        }
        let (settings, problems) = self.draft.read();
        let mut apply = false;
        ui.vertical(|ui| {
            ui.set_max_width(WIDTH);
            let actions = tokens::SIZE_CONTROL_H + 2.0 * ui.spacing().item_spacing.y;
            let height = (ui.available_height() - actions).max(0.0);
            ScrollArea::vertical().auto_shrink(false).max_height(height).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 24.0;
                self.show_buffer(ui, frame, situation, &settings, &problems);
                self.show_video(ui, situation, &problems);
                self.show_sound(ui, situation);
                self.show_clips(ui, frame, &problems);
                self.show_start(ui);
            });
            apply = self.show_actions(ui, situation, &settings, problems.is_empty());
        });
        apply.then_some(settings)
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
            let label = if situation.failed { "Start recording again" } else { "Apply" };
            let button = Button::new(Variant::Primary, label);
            apply = ui.add_enabled(valid && (changed || situation.failed), button).clicked();
            let undo = Button::new(Variant::Secondary, "Undo changes");
            if ui.add_enabled(changed, undo).clicked() {
                self.draft = Draft::of(situation.current);
            }
            let hint = if !valid {
                "Correct the marked settings first."
            } else if !changed || situation.failed {
                ""
            } else if situation.current.needs_new_buffer(settings) {
                "These changes start a new buffer."
            } else {
                "These changes apply without stopping."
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
        let size = encoded_size(situation.captured.unwrap_or(FULL_HD), settings.output_scale);
        let estimate = format!(
            "At most {} on disk for {}:{:02} at {} x {}.",
            file_size(settings.estimated_bytes(size)),
            settings.buffer_seconds / 60,
            settings.buffer_seconds % 60,
            size.width,
            size.height
        );
        let automatic = Settings { max_disk_gb: None, ..settings.clone() }.max_disk_bytes(size);
        let draft = &mut self.draft;
        let mut choose = false;
        fieldset(ui, "Buffer", &estimate, |ui| {
            let name = "Length in seconds";
            let problem = find(problems, "buffer_seconds");
            number(ui, name, "", problem, &mut draft.buffer_seconds);
            let name = "Disk limit in GB";
            let hint = format!("Empty means {}, twice the estimate.", file_size(automatic));
            let problem = find(problems, "max_disk_gb");
            number(ui, name, &hint, problem, &mut draft.max_disk_gb);
            let default = buffer::buffer_folder(&Settings::default());
            let hint =
                describe_default(default.ok().as_deref(), "Changing it starts a new buffer.");
            choose = folder(ui, "Buffer folder", &hint, &mut draft.buffer_folder);
        });
        if choose {
            self.choose(ui, frame, Folder::Buffer);
        }
    }

    fn show_video(&mut self, ui: &mut Ui, situation: &Situation, problems: &Problems) {
        let draft = &mut self.draft;
        let mut description = "Changing any of these starts a new buffer.".to_owned();
        if let Some(encoder) = situation.encoder {
            description = format!("{description} {}", describe_encoder(encoder));
        }
        fieldset(ui, "Video", &description, |ui| {
            field(ui, "Quality", "", None, |ui| {
                let options =
                    [(Quality::Low, "Low"), (Quality::Medium, "Medium"), (Quality::High, "High")];
                segmented(ui, &mut draft.rest.quality, &options);
            });
            let name = "Bitrate limit in Mbit/s";
            let hint = "Empty means the limit that comes with the quality.";
            let problem = find(problems, "custom_bitrate_mbps");
            number(ui, name, hint, problem, &mut draft.custom_bitrate_mbps);
            field(
                ui,
                "Codec",
                "HEVC files are smaller, but fewer programs open them.",
                None,
                |ui| {
                    let options = [(Codec::H264, "H.264"), (Codec::Hevc, "HEVC")];
                    segmented(ui, &mut draft.rest.codec, &options);
                },
            );
            field(ui, "Resolution", "", None, |ui| {
                let options = [
                    (OutputScale::Full, "Full"),
                    (OutputScale::ThreeQuarters, "75%"),
                    (OutputScale::Half, "50%"),
                ];
                segmented(ui, &mut draft.rest.output_scale, &options);
            });
            let hint = "A cap drops frames, so they can't be reviewed or exported.";
            field(ui, "Frame-rate cap", hint, None, |ui| {
                let options = [
                    (FrameRateCap::Off, "Off"),
                    (FrameRateCap::Fps120, "120"),
                    (FrameRateCap::Fps60, "60"),
                    (FrameRateCap::Fps30, "30"),
                ];
                segmented(ui, &mut draft.rest.frame_rate_cap, &options);
            });
            let name = "Keyframe interval in milliseconds";
            let hint =
                "Fast exports start and end at keyframes. Shorter intervals take more space.";
            let problem = find(problems, "keyframe_interval_ms");
            number(ui, name, hint, problem, &mut draft.keyframe_interval_ms);
            checkbox(ui, &mut draft.rest.capture_cursor, "Record the mouse pointer");
            let hint = "Part of its name. Empty means the one that drives the game's monitor.";
            field(ui, "Graphics adapter", hint, None, |ui| {
                let adapter = draft.rest.capture_adapter.get_or_insert_default();
                text_input(ui, "Graphics adapter", adapter, TEXT, false);
            });
        });
    }

    fn show_sound(&mut self, ui: &mut Ui, situation: &Situation) {
        fieldset(ui, "Sound", "Changing this starts a new buffer.", |ui| {
            checkbox(ui, &mut self.draft.rest.audio, "Record the game's sound");
            if situation.heard == Some(Heard::Everything) {
                let text = "This version of Windows can't record the game alone, so the sound of \
                            all programs is recorded.";
                ui.label(RichText::new(text).color(theme::colors(ui).text_muted));
            }
        });
    }

    fn show_clips(&mut self, ui: &mut Ui, frame: &eframe::Frame, problems: &Problems) {
        let draft = &mut self.draft;
        let mut choose = false;
        fieldset(ui, "Clips", "", |ui| {
            let problem = find(problems, "save_hotkey");
            let hint = "Saves a clip while the game has the focus, for example Ctrl+Alt+F10.";
            field(ui, "Hotkey", hint, Some(problem), |ui| {
                let keys = &mut draft.rest.save_hotkey;
                text_input(ui, "Hotkey", keys, TEXT, !problem.is_empty());
            });
            let name = "Seconds the hotkey saves";
            let problem = find(problems, "hotkey_save_seconds");
            number(ui, name, "", problem, &mut draft.hotkey_save_seconds);
            let default = buffer::clips_folder(&Settings::default());
            let hint = describe_default(default.ok().as_deref(), "");
            choose = folder(ui, "Clips folder", &hint, &mut draft.clips_folder);
        });
        if choose {
            self.choose(ui, frame, Folder::Clips);
        }
    }

    fn show_start(&mut self, ui: &mut Ui) {
        let description = "Applies at once. rewind then waits beside the clock, and records \
                           the program you chose last as soon as it opens.";
        fieldset(ui, "Start", description, |ui| {
            let mut starts = self.starts;
            if checkbox(ui, &mut starts, "Start with Windows").changed() {
                match autostart::set(starts) {
                    Ok(()) => self.starts = starts,
                    Err(error) => {
                        tracing::error!(%error, "can't change whether Windows starts rewind");
                        self.problem = Some(format!("Starting with Windows can't change: {error}"));
                    }
                }
            }
        });
    }

    fn choose(&mut self, ui: &Ui, frame: &eframe::Frame, which: Folder) {
        if self.choosing.is_some() {
            return;
        }
        let dialog = rfd::FileDialog::new().set_title("Choose a folder").set_parent(frame);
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

    /// The settings, and what is wrong with them. A number that can't be read keeps
    /// the value it had.
    fn read(&self) -> (Settings, Problems) {
        let mut problems = Problems::new();
        let mut number = |name, text: &str| {
            let read = text.trim().parse::<u32>();
            if read.is_err() {
                problems.push((name, "Enter a whole number.".to_owned()));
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
                    format!("Enter a number from {min} to {max}.")
                }
                InvalidSetting::Empty { .. } => "This can't be empty.".to_owned(),
            };
            problems.push((name, text));
        }
        if !settings.save_hotkey.trim().is_empty() && !hotkeys::is_valid(&settings.save_hotkey) {
            let text = "This isn't a hotkey. Join keys with +, for example Ctrl+Alt+F10.";
            problems.push(("save_hotkey", text.to_owned()));
        }
        (settings, problems)
    }
}

fn describe_encoder(encoder: EncoderInUse) -> String {
    let name = encoder.name;
    match (encoder.kind, encoder.hand_off) {
        (EncoderKind::MediaFoundation, _) => format!("The processor encodes, with {name}."),
        (_, HandOff::ZeroCopy) => format!("The graphics card encodes, with {name}."),
        (_, HandOff::CpuCopy) => format!(
            "The graphics card encodes, with {name}. Frames go through main memory, which \
             takes more of the processor."
        ),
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

/// Returns whether to choose the folder in a dialog.
fn folder(ui: &mut Ui, name: &str, hint: &str, text: &mut String) -> bool {
    field(ui, name, hint, None, |ui| {
        ui.horizontal(|ui| {
            text_input(ui, name, text, PATH.min(ui.available_width() - 90.0), false);
            ui.add(Button::new(Variant::Secondary, "Choose")).clicked()
        })
        .inner
    })
}

fn describe_default(folder: Option<&Path>, more: &str) -> String {
    let default = folder.map(|folder| format!("Empty means {}.", folder.display()));
    [default.as_deref().unwrap_or_default(), more].join(" ").trim().to_owned()
}

fn file_size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 1000.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.1} GB", megabytes / 1000.0)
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
