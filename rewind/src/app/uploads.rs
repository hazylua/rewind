use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{RichText, Ui};
use self_egui::theme;
use self_egui::widgets::{
    Button, NavItem, Variant, dialog, field, fieldset, meter, segmented, select, text_input,
};

use super::viewer::row;
use crate::ffi::shell;
use crate::messages::message;
use crate::upload::{Destination, Playlist, Playlists, Stage, State, Upload, Uploads, Visibility};

const TITLE_WIDTH: f32 = 470.0;

pub struct UploadScreen {
    uploads: Uploads,
    open: Option<Open>,
    last: Last,
    file: PathBuf,
    problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Last {
    visibility: Visibility,
    playlist: Option<Playlist>,
}

enum Open {
    Form(Upload),
    Progress { is_copied: bool },
}

enum Choice {
    SignIn,
    Start,
    Retry,
    Close,
    Cancel,
    OpenVideo,
    CopyLink,
}

impl UploadScreen {
    pub fn new(uploads: Uploads, folder: &Path) -> Self {
        let file = folder.join("last-upload.txt");
        let last = fs::read_to_string(&file).ok().and_then(|text| Last::from_text(&text));
        Self { uploads, open: None, last: last.unwrap_or_default(), file, problem: None }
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
                visibility: self.last.visibility,
                playlist: self.last.playlist.clone(),
            }));
            self.uploads.load_playlists();
        }
    }

    pub fn show_in_sidebar(&mut self, ui: &mut Ui) -> bool {
        let Some((_, state)) = self.uploads.current() else { return false };
        let (label, done) = match state {
            State::Working(Stage::SigningIn) => (message!("upload.signingIn"), None),
            State::Working(Stage::Sending(done)) => (message!("upload.working"), Some(done)),
            State::Done(_) => (message!("upload.done"), None),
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
                    self.last.playlist = None;
                    self.last.save(&self.file);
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
                let playlists = self.uploads.playlists();
                let mut signs_in = false;
                let chosen = dialog(
                    ui,
                    &title,
                    |ui| {
                        show_form(ui, destination, upload, problem.as_deref());
                        if destination.has_playlists() {
                            let last = self.last.playlist.as_ref();
                            signs_in = show_playlists(ui, &playlists, last, &mut upload.playlist);
                        }
                    },
                    |ui| choose_in_form(ui, is_valid, destination.is_signed_in()),
                );
                if signs_in { Some(Some(Choice::SignIn)) } else { chosen }
            }
            Open::Progress { is_copied } => {
                let Some((upload, state)) = self.uploads.current() else {
                    self.open = None;
                    return;
                };
                let content = |ui: &mut Ui| show_state(ui, upload, &state);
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
            Choice::SignIn => self.uploads.sign_in_for_playlists(),
            Choice::Start => {
                if let Some(Open::Form(upload)) = self.open.take() {
                    let (visibility, playlist) = (upload.visibility, upload.playlist.clone());
                    self.last = Last { visibility, playlist };
                    self.last.save(&self.file);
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
                if let Some((_, State::Done(uploaded))) = self.uploads.current() {
                    shell::open_page(&uploaded.url);
                }
                self.close();
            }
            Choice::CopyLink => {
                if let Some((_, State::Done(uploaded))) = self.uploads.current() {
                    ui.ctx().copy_text(uploaded.url);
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
        self.uploads.stop_listing();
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

fn show_playlists(
    ui: &mut Ui,
    playlists: &Playlists,
    last: Option<&Playlist>,
    chosen: &mut Option<Playlist>,
) -> bool {
    let known: Vec<&Playlist> = match playlists {
        Playlists::Found(found) => found.iter().collect(),
        _ => last.into_iter().collect(),
    };
    let position = chosen
        .as_ref()
        .and_then(|chosen| known.iter().position(|playlist| playlist.id == chosen.id));
    *chosen = position.map(|position| known[position].clone());
    let problem = match playlists {
        Playlists::Failed(error) => message!("upload.playlistsFailed", error = error),
        _ => String::new(),
    };
    let width = TITLE_WIDTH.min(ui.available_width());
    let name = message!("upload.playlist");
    field(ui, name, "", Some(&problem), |ui| {
        let is_signed_out = matches!(playlists, Playlists::SignedOut | Playlists::SigningIn);
        if !is_signed_out || !known.is_empty() {
            let mut names = vec![message!("upload.playlistNone")];
            names.extend(known.iter().map(|playlist| &*playlist.title));
            let index = position.map_or(0, |position| position + 1);
            let pick = |ui: &mut Ui| select(ui, name, &names, index, width);
            let is_loaded = !matches!(playlists, Playlists::Loading);
            if let Some(picked) = ui.add_enabled_ui(is_loaded, pick).inner {
                *chosen = picked.checked_sub(1).map(|at| known[at].clone());
            }
        }
        match playlists {
            Playlists::SignedOut => {
                let label = message!("upload.signInForPlaylists");
                ui.add(Button::new(Variant::Secondary, label)).clicked()
            }
            Playlists::SigningIn => {
                ui.label(message!("upload.waitingForSignIn"));
                false
            }
            _ => false,
        }
    })
}

fn choose_in_form(ui: &mut Ui, is_valid: bool, is_signed_in: bool) -> Option<Choice> {
    let label = if is_signed_in { message!("upload.start") } else { message!("upload.signIn") };
    if ui.add_enabled(is_valid, Button::new(Variant::Primary, label)).clicked() {
        return Some(Choice::Start);
    }
    let cancel = Button::new(Variant::Secondary, message!("upload.cancel"));
    ui.add(cancel).clicked().then_some(Choice::Close)
}

fn show_state(ui: &mut Ui, upload: &Upload, state: &State) {
    let title = &upload.title;
    match state {
        State::Working(Stage::SigningIn) => {
            ui.label(message!("upload.waitingForSignIn"));
        }
        State::Working(Stage::Sending(done)) => {
            ui.label(message!("upload.sending", title = title));
            meter(ui, *done);
        }
        State::Done(uploaded) => {
            ui.label(message!("upload.uploaded", title = title));
            ui.label(RichText::new(&uploaded.url).color(theme::colors(ui).text_muted));
            if let (Some(error), Some(playlist)) = (&uploaded.playlist_error, &upload.playlist) {
                let text =
                    message!("upload.notInPlaylist", playlist = playlist.title, error = error);
                ui.label(RichText::new(text).color(theme::colors(ui).danger));
            }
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
        State::Done(_) => {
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

impl Default for Last {
    fn default() -> Self {
        Self { visibility: Visibility::Private, playlist: None }
    }
}

impl Last {
    fn from_text(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let visibility = match lines.next()? {
            "private" => Visibility::Private,
            "unlisted" => Visibility::Unlisted,
            "public" => Visibility::Public,
            _ => return None,
        };
        let playlist = lines
            .next()
            .zip(lines.next())
            .map(|(id, title)| Playlist { id: id.to_owned(), title: title.to_owned() });
        Some(Self { visibility, playlist })
    }

    fn to_text(&self) -> String {
        let visibility = match self.visibility {
            Visibility::Private => "private",
            Visibility::Unlisted => "unlisted",
            Visibility::Public => "public",
        };
        match &self.playlist {
            Some(Playlist { id, title }) => format!("{visibility}\n{id}\n{title}"),
            None => visibility.to_owned(),
        }
    }

    fn save(&self, file: &Path) {
        if let Err(error) = fs::write(file, self.to_text()) {
            tracing::warn!(%error, "can't remember the choices for the next upload");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_choices_come_back_from_their_file() {
        let playlist = Playlist { id: "PL1".to_owned(), title: "Combos, \"best\"".to_owned() };
        for last in [
            Last::default(),
            Last { visibility: Visibility::Unlisted, playlist: Some(playlist) },
            Last { visibility: Visibility::Public, playlist: None },
        ] {
            assert_eq!(Last::from_text(&last.to_text()), Some(last));
        }
        assert_eq!(Last::from_text(""), None);
        assert_eq!(Last::from_text("secret"), None);
    }
}
