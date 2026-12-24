use std::path::Path;

use eframe::egui::{RichText, Ui};
use self_egui::theme;
use self_egui::widgets::{
    Button, NavItem, Variant, dialog, field, fieldset, meter, segmented, text_input,
};

use super::viewer::row;
use crate::ffi::shell;
use crate::messages::message;
use crate::upload::{Destination, Stage, State, Upload, Uploads, Visibility};

const TITLE_WIDTH: f32 = 470.0;

pub struct UploadScreen {
    uploads: Uploads,
    open: Option<Open>,
    visibility: Visibility,
    problem: Option<String>,
}

enum Open {
    Form(Upload),
    Progress { is_copied: bool },
}

enum Choice {
    Start,
    Retry,
    Close,
    Cancel,
    OpenVideo,
    CopyLink,
}

impl UploadScreen {
    pub fn new(uploads: Uploads) -> Self {
        Self { uploads, open: None, visibility: Visibility::Private, problem: None }
    }

    pub fn is_working(&self) -> bool {
        self.uploads.is_working()
    }

    pub fn show_button(&mut self, ui: &mut Ui, clip: Option<(&Path, &str)>) {
        let label = message!("upload.to", destination = self.uploads.destination().name());
        let enabled = clip.is_some() && !self.is_working();
        let clicked = ui.add_enabled(enabled, Button::new(Variant::Secondary, &label)).clicked();
        if let Some((path, name)) = clip.filter(|_| clicked) {
            self.open = Some(Open::Form(Upload {
                clip: path.to_owned(),
                title: name.to_owned(),
                visibility: self.visibility,
            }));
        }
    }

    pub fn show_in_sidebar(&mut self, ui: &mut Ui) -> bool {
        let Some((_, state)) = self.uploads.current() else { return false };
        let (label, done) = match state {
            State::Working(Stage::SigningIn) => (message!("upload.signingIn"), None),
            State::Working(Stage::Sending(done)) => (message!("upload.working"), Some(done)),
            State::Done { .. } => (message!("upload.done"), None),
            State::Failed(_) => (message!("upload.failed"), None),
        };
        let percent = done.map(|done| format!("{:.0}%", done * 100.0));
        let item = NavItem::new(label);
        let item = match &percent {
            Some(percent) => item.count(percent),
            None => item,
        };
        ui.add_space(12.0);
        let clicked = ui.add(item).clicked();
        if clicked {
            self.open = Some(Open::Progress { is_copied: false });
        }
        clicked
    }

    pub fn show_settings(&mut self, ui: &mut Ui) {
        let destination = self.uploads.destination();
        if !destination.is_signed_in() && self.problem.is_none() {
            return;
        }
        fieldset(ui, destination.name(), "", |ui| {
            row(ui, |ui| {
                let sign_out = Button::new(Variant::Secondary, message!("upload.signOut"));
                if ui.add_enabled(!self.uploads.is_working(), sign_out).clicked() {
                    self.problem = destination.sign_out().err().map(|error| {
                        tracing::error!(%error, "can't sign out");
                        message!("upload.signOutFailed", error = error)
                    });
                }
                if let Some(problem) = &self.problem {
                    ui.label(RichText::new(problem).color(theme::colors(ui).danger));
                }
            });
        });
    }

    pub fn show_dialog(&mut self, ui: &Ui) {
        let Some(open) = &mut self.open else { return };
        let title = message!("upload.to", destination = self.uploads.destination().name());
        let choice = match open {
            Open::Form(upload) => {
                let destination = self.uploads.destination();
                let problem = destination.title_problem(&upload.title);
                let is_valid = problem.is_none();
                dialog(
                    ui,
                    &title,
                    |ui| show_form(ui, destination, upload, problem.as_deref()),
                    |ui| choose_in_form(ui, is_valid, destination.is_signed_in()),
                )
            }
            Open::Progress { is_copied } => {
                let Some((upload, state)) = self.uploads.current() else {
                    self.open = None;
                    return;
                };
                let content = |ui: &mut Ui| show_state(ui, &upload.title, &state);
                dialog(ui, &title, content, |ui| choose_in_progress(ui, &state, *is_copied))
            }
        };
        match choice {
            None => self.close(),
            Some(None) => return,
            Some(Some(choice)) => self.act(ui, choice),
        }
        ui.ctx().request_repaint();
    }

    fn act(&mut self, ui: &Ui, choice: Choice) {
        match choice {
            Choice::Close => self.close(),
            Choice::Start => {
                if let Some(Open::Form(upload)) = self.open.take() {
                    self.visibility = upload.visibility;
                    self.start(upload);
                }
            }
            Choice::Retry => {
                if let Some(upload) = self.uploads.current().map(|(upload, _)| upload.clone()) {
                    self.start(upload);
                }
            }
            Choice::Cancel => {
                self.uploads.clear();
                self.open = None;
            }
            Choice::OpenVideo => {
                if let Some((_, State::Done { url })) = self.uploads.current() {
                    shell::open_page(&url);
                }
                self.close();
            }
            Choice::CopyLink => {
                if let Some((_, State::Done { url })) = self.uploads.current() {
                    ui.ctx().copy_text(url);
                }
                self.open = Some(Open::Progress { is_copied: true });
            }
        }
    }

    fn start(&mut self, upload: Upload) {
        self.uploads.start(upload);
        self.open = Some(Open::Progress { is_copied: false });
    }

    fn close(&mut self) {
        if matches!(self.open.take(), Some(Open::Progress { .. })) && !self.is_working() {
            self.uploads.clear();
        }
    }
}

fn show_form(
    ui: &mut Ui,
    destination: &dyn Destination,
    upload: &mut Upload,
    problem: Option<&str>,
) {
    ui.spacing_mut().item_spacing.y = 12.0;
    let width = TITLE_WIDTH.min(ui.available_width());
    field(ui, message!("upload.title"), "", Some(problem.unwrap_or_default()), |ui| {
        text_input(ui, message!("upload.title"), &mut upload.title, width, problem.is_some());
    });
    let options: Vec<_> = destination
        .visibilities()
        .iter()
        .map(|&visibility| (visibility, visibility_name(visibility)))
        .collect();
    if !options.is_empty() {
        field(ui, message!("upload.visibility"), "", None, |ui| {
            segmented(ui, &mut upload.visibility, &options);
        });
    }
}

fn choose_in_form(ui: &mut Ui, is_valid: bool, is_signed_in: bool) -> Option<Choice> {
    let label = if is_signed_in { message!("upload.start") } else { message!("upload.signIn") };
    if ui.add_enabled(is_valid, Button::new(Variant::Primary, label)).clicked() {
        return Some(Choice::Start);
    }
    let cancel = Button::new(Variant::Secondary, message!("upload.cancel"));
    ui.add(cancel).clicked().then_some(Choice::Close)
}

fn show_state(ui: &mut Ui, title: &str, state: &State) {
    match state {
        State::Working(Stage::SigningIn) => {
            ui.label(message!("upload.waitingForSignIn"));
        }
        State::Working(Stage::Sending(done)) => {
            ui.label(message!("upload.sending", title = title));
            meter(ui, *done);
        }
        State::Done { url } => {
            ui.label(message!("upload.uploaded", title = title));
            ui.label(RichText::new(url).color(theme::colors(ui).text_muted));
        }
        State::Failed(error) => {
            let text = message!("upload.notUploaded", title = title, error = error);
            ui.label(RichText::new(text).color(theme::colors(ui).danger));
        }
    }
}

fn choose_in_progress(ui: &mut Ui, state: &State, is_copied: bool) -> Option<Choice> {
    let mut choice = None;
    let mut offer = |variant, label, chosen| {
        if ui.add(Button::new(variant, label)).clicked() {
            choice = Some(chosen);
        }
    };
    match state {
        State::Working(_) => {
            offer(Variant::Secondary, message!("upload.cancelUpload"), Choice::Cancel);
        }
        State::Done { .. } => {
            let copy =
                if is_copied { message!("upload.copied") } else { message!("upload.copyLink") };
            offer(Variant::Primary, message!("upload.open"), Choice::OpenVideo);
            offer(Variant::Secondary, copy, Choice::CopyLink);
        }
        State::Failed(_) => {
            offer(Variant::Primary, message!("upload.tryAgain"), Choice::Retry);
            offer(Variant::Secondary, message!("upload.cancel"), Choice::Close);
        }
    }
    choice
}

fn visibility_name(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Private => message!("upload.visibilityPrivate"),
        Visibility::Unlisted => message!("upload.visibilityUnlisted"),
        Visibility::Public => message!("upload.visibilityPublic"),
    }
}
