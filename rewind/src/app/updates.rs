use std::time::{Duration, Instant};

use eframe::egui::{RichText, Ui};
use rewind_core::release::Release;
use self_egui::theme;
use self_egui::widgets::{
    Button, NavItem, Tone, Variant, checkbox, dialog, fieldset, meter, notice,
};

use crate::messages::message;
use crate::update::{self, State, Updates};

const SHOWN: Duration = Duration::from_secs(60);

pub struct UpdateScreen {
    updates: Updates,
    is_open: bool,
    updated: Option<Instant>,
    failed: bool,
}

#[derive(Clone, Copy)]
pub struct Work {
    pub is_recording: bool,
    pub is_exporting: bool,
    pub is_uploading: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Update,
    Close,
    Cancel,
    ReadNotes,
}

impl UpdateScreen {
    pub fn new(updates: Updates, updated_from: Option<&str>) -> Self {
        let is_newer = updated_from.map(update::is_newer_than);
        if let (Some(from), Some(is_newer)) = (updated_from, is_newer) {
            tracing::info!("{} from {from}", if is_newer { "updated" } else { "not updated" });
        }
        Self {
            updates,
            is_open: false,
            updated: (is_newer == Some(true)).then(Instant::now),
            failed: is_newer == Some(false),
        }
    }

    pub fn set_automatic(&self, checks: bool) {
        self.updates.set_automatic(checks);
    }

    pub fn show_failure(&mut self, ui: &mut Ui) {
        if self.failed {
            let text = message!("update.failed", log = self.updates.log().display());
            self.failed = !notice(ui, Tone::Danger, &text);
        }
    }

    pub fn show_in_sidebar(&mut self, ui: &mut Ui) -> bool {
        let state = self.updates.state();
        let Some(release) = offered(&state) else { return false };
        let label = message!("update.to", version = release.version);
        ui.add_space(12.0);
        let clicked = ui.add(NavItem::new(&label)).clicked();
        self.is_open |= clicked;
        clicked
    }

    pub fn result(&self) -> Option<String> {
        self.updated.filter(|updated| updated.elapsed() < SHOWN)?;
        Some(message!("update.updated", version = update::current_version()))
    }

    pub fn show_settings(&mut self, ui: &mut Ui, is_automatic: &mut bool) {
        let version = message!("update.version", version = update::current_version());
        fieldset(ui, message!("update.title"), &version, |ui| {
            checkbox(ui, is_automatic, message!("update.checkAutomatically"));
            super::viewer::row(ui, |ui| {
                let state = self.updates.state();
                if let Some(release) = offered(&state) {
                    let label = message!("update.to", version = release.version);
                    self.is_open |= ui.add(Button::new(Variant::Primary, &label)).clicked();
                    return;
                }
                let check = Button::new(Variant::Secondary, message!("update.check"));
                if ui.add_enabled(state != State::Checking, check).clicked() {
                    self.updates.check();
                }
                let colors = theme::colors(ui);
                match state {
                    State::Checking => muted(ui, message!("update.checking")),
                    State::Newest => muted(ui, message!("update.newest")),
                    State::NotChecked(error) => {
                        let text = message!("update.notChecked", error = error);
                        ui.label(RichText::new(text).color(colors.danger));
                    }
                    _ => {}
                }
            });
        });
    }

    pub fn show_dialog(&mut self, ui: &Ui, work: Work) {
        if !self.is_open {
            return;
        }
        let state = self.updates.state();
        let Some(release) = offered(&state) else {
            self.is_open = false;
            return;
        };
        let title = message!("update.to", version = release.version);
        let content = |ui: &mut Ui| show_state(ui, &state, work);
        let choice = dialog(ui, &title, content, |ui| choose(ui, &state, work));
        match choice {
            None | Some(Some(Choice::Close)) => {
                self.updates.cancel();
                self.is_open = false;
            }
            Some(Some(Choice::Cancel)) => self.updates.cancel(),
            Some(Some(Choice::Update)) => {
                self.updates.update(release.clone(), work.is_recording);
            }
            Some(Some(Choice::ReadNotes)) => update::open_release_page(release),
            Some(None) => return,
        }
        ui.ctx().request_repaint();
    }
}

fn offered(state: &State) -> Option<&Release> {
    match state {
        State::Available(release)
        | State::Downloading(release, _)
        | State::Installing(release)
        | State::NotUpdated(release, _) => Some(release),
        State::Unknown | State::Checking | State::Newest | State::NotChecked(_) => None,
    }
}

fn show_state(ui: &mut Ui, state: &State, work: Work) {
    match state {
        State::Downloading(_, done) => {
            ui.horizontal(|ui| {
                ui.label(message!("update.downloading"));
                meter(ui, *done);
            });
        }
        State::Installing(_) => {
            ui.label(message!("update.installing"));
        }
        State::NotUpdated(_, error) => {
            let text = message!("update.notUpdated", error = error);
            ui.label(RichText::new(text).color(theme::colors(ui).danger));
        }
        _ if work.is_exporting => {
            ui.label(message!("update.waitForExport"));
        }
        _ if work.is_uploading => {
            ui.label(message!("update.waitForUpload"));
        }
        _ if work.is_recording => {
            ui.label(message!("update.interruptsRecording"));
        }
        _ => {
            ui.label(message!("update.restarts"));
        }
    }
}

fn choose(ui: &mut Ui, state: &State, work: Work) -> Option<Choice> {
    let mut choice = None;
    let mut offer = |enabled, variant, label, chosen| {
        if ui.add_enabled(enabled, Button::new(variant, label)).clicked() {
            choice = Some(chosen);
        }
    };
    match state {
        State::Installing(_) => {}
        State::Downloading(..) => {
            offer(true, Variant::Secondary, message!("update.cancel"), Choice::Cancel);
        }
        state => {
            let label = match state {
                State::NotUpdated(..) => message!("update.tryAgain"),
                _ => message!("update.start"),
            };
            let can_start = !work.is_exporting && !work.is_uploading;
            offer(can_start, Variant::Primary, label, Choice::Update);
            offer(true, Variant::Secondary, message!("update.cancel"), Choice::Close);
            offer(true, Variant::Ghost, message!("update.notes"), Choice::ReadNotes);
        }
    }
    choice
}

fn muted(ui: &mut Ui, text: &str) {
    let color = theme::colors(ui).text_muted;
    ui.label(RichText::new(text).color(color));
}
