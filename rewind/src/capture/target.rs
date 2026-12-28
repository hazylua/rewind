use rewind_core::placement::Size;
use windows_capture::monitor::Monitor;
use windows_capture::window::{self, Window};

use super::{is_cloaked, is_showing, visible_size};

use crate::messages::message;

#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    #[error("{}", message!("capture.windowNotFound", text = .0))]
    NotFound(String),
    #[error("{}", message!("capture.windowsAmbiguous", titles = .0.join(", ")))]
    Ambiguous(Vec<String>),
    #[error("{}", message!("capture.cantListWindows", error = .0))]
    List(#[from] window::Error),
    #[error("{}", message!("capture.notShowing", title = .0))]
    NotShowing(String),
}

pub fn list_windows() -> Result<Vec<(String, Window)>, TargetError> {
    let titled = |window: Window| {
        let title = window.title().ok().filter(|title| !title.is_empty())?;
        Some((title, window))
    };
    Ok(Window::enumerate()?.into_iter().filter_map(titled).collect())
}

pub fn find_window(text: &str) -> Result<(String, Window), TargetError> {
    let wanted = text.to_lowercase();
    let mut windows = list_windows()?;
    if let Some(exact) = windows.iter().position(|(title, _)| title.to_lowercase() == wanted) {
        return Ok(windows.swap_remove(exact));
    }
    windows.retain(|(title, _)| title.to_lowercase().contains(&wanted));
    match windows.len() {
        0 => Err(TargetError::NotFound(text.to_owned())),
        1 => Ok(windows.remove(0)),
        _ => Err(TargetError::Ambiguous(windows.into_iter().map(|(title, _)| title).collect())),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub title: String,
    pub program: Option<String>,
}

impl Target {
    pub fn new(title: String, window: Window) -> Self {
        let target = Self::of(title, window);
        if target.program.is_none() {
            tracing::warn!("can't tell which program this is");
        }
        target
    }

    fn of(title: String, window: Window) -> Self {
        Self { title, program: window.process_name().ok() }
    }

    pub fn find(&self) -> Option<(String, Window)> {
        let windows = list_windows()
            .inspect_err(|error| tracing::warn!(%error, "can't look for the window"))
            .ok()?;
        let mut same_program = None;
        for (title, window) in windows {
            let matches = match &self.program {
                Some(program) => window.process_name().is_ok_and(|name| name == *program),
                None => title == self.title,
            };
            if !matches || !is_showing(window) {
                continue;
            }
            if title == self.title {
                return Some((title, window));
            }
            same_program.get_or_insert((title, window));
        }
        same_program
    }
}

#[derive(Clone, Debug)]
pub enum Wanted {
    Title(String),
    Program(Target),
}

impl Wanted {
    pub fn find(&self) -> Result<(String, Window), TargetError> {
        match self {
            Self::Title(text) => find_window(text),
            Self::Program(target) => {
                target.find().ok_or_else(|| TargetError::NotShowing(target.title.clone()))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub target: Target,
    pub size: Size,
}

const SMALLEST: u32 = 200;

fn is_large_enough(size: Size) -> bool {
    size.width >= SMALLEST && size.height >= SMALLEST
}

pub type Shown = (usize, Size);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenProgram {
    pub program: String,
    pub title: String,
    pub shown: Option<Shown>,
}

pub fn open_programs(among: &[Target]) -> Result<Vec<OpenProgram>, TargetError> {
    let mut open: Vec<OpenProgram> = Vec::new();
    for (title, window) in list_windows()? {
        let Ok(program) = window.process_name() else { continue };
        if !among.iter().any(|target| target.program.as_ref() == Some(&program)) {
            continue;
        }
        let is_shown = is_showing(window) && !is_cloaked(window);
        let size = is_shown.then(|| visible_size(window).ok()).flatten();
        let shown = size
            .filter(|size| is_large_enough(*size))
            .map(|size| (window.as_raw_hwnd() as usize, size));
        let found = OpenProgram { program, title, shown };
        match open.iter_mut().find(|known| known.program == found.program) {
            Some(known) if known.shown.is_none() => *known = found,
            Some(_) => {}
            None => open.push(found),
        }
    }
    Ok(open)
}

pub fn choices() -> Result<Vec<Choice>, TargetError> {
    let mut choices: Vec<Choice> = list_windows()?
        .into_iter()
        .filter(|(_, window)| is_showing(*window) && !is_cloaked(*window))
        .filter(|(_, window)| window.process_id().is_ok_and(|id| id != std::process::id()))
        .filter_map(|(title, window)| {
            let size = visible_size(window).ok()?;
            Some(Choice { target: Target::of(title, window), size })
        })
        .filter(|choice| is_large_enough(choice.size))
        .filter(|choice| !is_desktop(&choice.target))
        .collect();
    choices
        .sort_by_key(|Choice { target, .. }| (target.title.to_lowercase(), target.program.clone()));
    choices.dedup_by(|a, b| a.target == b.target);
    Ok(choices)
}

const USUAL_REFRESH_RATE: u32 = 60;

pub fn primary_refresh_rate() -> u32 {
    Monitor::primary().and_then(|monitor| monitor.refresh_rate()).unwrap_or(USUAL_REFRESH_RATE)
}

fn is_desktop(target: &Target) -> bool {
    let is_explorer = |name: &String| name.eq_ignore_ascii_case("explorer.exe");
    target.title == "Program Manager" && target.program.as_ref().is_some_and(is_explorer)
}
