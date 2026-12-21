use rewind_core::placement::Size;
use windows_capture::window::{self, Window};

use super::{is_cloaked, is_showing, visible_size};

#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    #[error("no open window has \"{0}\" in its title")]
    NotFound(String),
    #[error("several windows match, use more of the title: {}", .0.join(", "))]
    Ambiguous(Vec<String>),
    #[error("can't list the open windows: {0}")]
    List(#[from] window::Error),
    #[error("{0} has no window on screen. Open or restore it first")]
    NotShowing(String),
}

/// Open windows with a title, as `(title, window)`.
pub fn list_windows() -> Result<Vec<(String, Window)>, TargetError> {
    let titled = |window: Window| {
        // A window that closes while it's being listed has no title any more.
        let title = window.title().ok().filter(|title| !title.is_empty())?;
        Some((title, window))
    };
    Ok(Window::enumerate()?.into_iter().filter_map(titled).collect())
}

/// Finds the window whose title is `text`, or else the only one containing it,
/// ignoring case.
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

/// Remembers a window, to find the program's next one after it closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub title: String,
    /// The program's file name. `None` if Windows won't tell, which happens with
    /// games that protect themselves.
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

    /// A window of the same program that can be captured, preferably with the same
    /// title. Without a known program, only the title counts.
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

/// Which window to record.
#[derive(Clone, Debug)]
pub enum Wanted {
    /// The one with this title, or with this in its title.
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

/// A window that can be chosen from a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub target: Target,
    pub size: Size,
}

/// Smaller windows are tooltips and the like.
const SMALLEST: u32 = 200;

/// The windows on screen, without rewind's own and the desktop, sorted by title.
pub fn choices() -> Result<Vec<Choice>, TargetError> {
    let mut choices: Vec<Choice> = list_windows()?
        .into_iter()
        .filter(|(_, window)| is_showing(*window) && !is_cloaked(*window))
        .filter(|(_, window)| window.process_id().is_ok_and(|id| id != std::process::id()))
        .filter_map(|(title, window)| {
            let size = visible_size(window).ok()?;
            Some(Choice { target: Target::of(title, window), size })
        })
        .filter(|choice| choice.size.width >= SMALLEST && choice.size.height >= SMALLEST)
        .filter(|choice| !is_desktop(&choice.target))
        .collect();
    choices
        .sort_by_key(|Choice { target, .. }| (target.title.to_lowercase(), target.program.clone()));
    // Two windows of one program with the same title can't be told apart later.
    choices.dedup_by(|a, b| a.target == b.target);
    Ok(choices)
}

fn is_desktop(target: &Target) -> bool {
    let is_explorer = |name: &String| name.eq_ignore_ascii_case("explorer.exe");
    target.title == "Program Manager" && target.program.as_ref().is_some_and(is_explorer)
}
