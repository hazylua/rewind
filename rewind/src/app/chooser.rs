use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use eframe::egui::{Frame, Label, Margin, RichText, ScrollArea, Ui};
use rewind_core::placement::Size;
use self_egui::theme;
use self_egui::widgets::{Row, Tone, inset, notice, rows, sheet, work_area};

use crate::capture::{self, Choice, Target};
use crate::messages::message;

const LOOK: Duration = Duration::from_secs(1);
const SETTLED: Duration = Duration::from_secs(5);
const TEXT_INSET: Margin = Margin { left: 16, right: 16, top: 16, bottom: 0 };

pub struct Chooser {
    file: PathBuf,
    last: Option<Target>,
    choices: Vec<Choice>,
    looked: Option<Instant>,
    problem: Option<String>,
}

impl Chooser {
    pub fn new(folder: &Path) -> Self {
        let file = folder.join("last-program.txt");
        let last = fs::read_to_string(&file).ok().and_then(|text| from_text(&text));
        Self { file, last, choices: Vec::new(), looked: None, problem: None }
    }

    pub fn say(&mut self, problem: String) {
        self.problem = Some(problem);
    }

    pub fn last(&self) -> Option<&Target> {
        self.last.as_ref()
    }

    pub fn choices(&mut self, ui: &Ui) -> &[Choice] {
        self.look();
        ui.ctx().request_repaint_after(LOOK);
        &self.choices
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<Choice> {
        self.look();
        ui.ctx().request_repaint_after(LOOK);
        if let Some(problem) = &self.problem
            && notice(ui, Tone::Danger, problem)
        {
            self.problem = None;
        }
        if self.choices.is_empty() {
            let message = message!("chooser.noOpenWindows");
            sheet(ui, |ui| inset(ui, |ui| work_area(ui, ui.max_rect(), message)));
            return None;
        }
        let last = self.last.as_ref();
        let (before, others): (Vec<&Choice>, Vec<&Choice>) =
            self.choices.iter().partition(|choice| last.is_some_and(|last| is_same(last, choice)));
        let mut chosen = None;
        let list = |ui: &mut Ui| {
            let muted = theme::colors(ui).text_muted;
            Frame::new().inner_margin(TEXT_INSET).show(ui, |ui| {
                ui.label(message!("chooser.heading"));
                let hint = message!("chooser.hint");
                ui.add(Label::new(RichText::new(hint).color(muted)));
            });
            for (heading, choices) in
                [(message!("chooser.lastTime"), before), (message!("chooser.openWindows"), others)]
            {
                if choices.is_empty() {
                    continue;
                }
                Frame::new()
                    .inner_margin(TEXT_INSET)
                    .show(ui, |ui| ui.label(RichText::new(heading).color(muted)));
                rows(ui, |ui| {
                    for (index, choice) in choices.into_iter().enumerate() {
                        let id = (&choice.target.title, &choice.target.program);
                        let meta = describe(choice);
                        let row = Row::new(&choice.target.title, &meta).first(index == 0);
                        if ui.push_id(id, |ui| ui.add(row).clicked()).inner {
                            chosen = Some(choice.clone());
                        }
                    }
                });
            }
        };
        sheet(ui, |ui| ScrollArea::vertical().auto_shrink(false).show(ui, list));
        chosen
    }

    fn look(&mut self) {
        if self.looked.is_some_and(|looked| looked.elapsed() < LOOK) {
            return;
        }
        self.looked = Some(Instant::now());
        match capture::choices() {
            Ok(choices) => self.choices = choices,
            Err(error) => self.problem = Some(error.to_string()),
        }
    }

    pub fn remember(&mut self, target: &Target) {
        self.last = Some(target.clone());
        if let Err(error) = write(&self.file, target) {
            tracing::warn!(%error, "can't remember the program for the next start");
        }
    }
}

fn write(file: &Path, target: &Target) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, to_text(target))
}

pub fn to_text(target: &Target) -> String {
    let title = target.title.replace(['\r', '\n'], " ");
    format!("{}\n{title}\n", target.program.as_deref().unwrap_or_default())
}

pub fn from_text(text: &str) -> Option<Target> {
    let mut lines = text.lines();
    let program = Some(lines.next()?.to_owned()).filter(|program| !program.is_empty());
    let title = lines.next().filter(|title| !title.is_empty())?.to_owned();
    Some(Target { title, program })
}

fn is_same(last: &Target, choice: &Choice) -> bool {
    match &last.program {
        Some(_) => last.program == choice.target.program,
        None => last.title == choice.target.title,
    }
}

fn describe(choice: &Choice) -> String {
    let Size { width, height } = choice.size;
    match &choice.target.program {
        Some(program) => format!("{program}, {width} x {height}"),
        None => format!("{width} x {height}"),
    }
}

pub struct Settling<T> {
    seen: Option<(T, Instant)>,
}

impl<T: PartialEq> Settling<T> {
    pub fn new() -> Self {
        Self { seen: None }
    }

    pub fn has_settled(&mut self, found: Option<T>, now: Instant) -> bool {
        let Some(found) = found else {
            self.seen = None;
            return false;
        };
        match &self.seen {
            Some((before, since)) if *before == found => now.duration_since(*since) >= SETTLED,
            _ => {
                self.seen = Some((found, now));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(title: &str, program: Option<&str>) -> Target {
        Target { title: title.to_owned(), program: program.map(str::to_owned) }
    }

    #[test]
    fn remembers_what_was_chosen() {
        for target in [target("Path of Exile 2", Some("game.exe")), target("A game", None)] {
            assert_eq!(from_text(&to_text(&target)), Some(target));
        }
        assert_eq!(from_text(""), None);
        assert_eq!(from_text("game.exe\n"), None);
    }

    #[test]
    fn knows_the_program_again_with_another_title() {
        let choice = |title, program| Choice {
            target: target(title, program),
            size: Size { width: 1920, height: 1080 },
        };
        let last = target("Game 1.0", Some("game.exe"));
        assert!(is_same(&last, &choice("Game 1.1", Some("game.exe"))));
        assert!(!is_same(&last, &choice("Game 1.0", Some("browser.exe"))));
        assert!(is_same(&target("Game", None), &choice("Game", None)));
        assert_eq!(describe(&choice("Game", Some("game.exe"))), "game.exe, 1920 x 1080");
    }

    #[test]
    fn waits_until_the_window_keeps_its_size() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut settling = Settling::new();
        assert!(!settling.has_settled(Some("small"), at(0)));
        assert!(!settling.has_settled(Some("small"), at(4)));
        assert!(!settling.has_settled(Some("large"), at(5)));
        assert!(!settling.has_settled(None, at(7)));
        assert!(!settling.has_settled(Some("large"), at(8)));
        assert!(!settling.has_settled(Some("large"), at(12)));
        assert!(settling.has_settled(Some("large"), at(13)));
    }
}
