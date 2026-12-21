use windows_capture::window::{self, Window};

use super::is_showing;

#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    #[error("no open window has \"{0}\" in its title")]
    NotFound(String),
    #[error("several windows match, use more of the title: {}", .0.join(", "))]
    Ambiguous(Vec<String>),
    #[error("can't list the open windows: {0}")]
    List(#[from] window::Error),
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
pub struct Target {
    title: String,
    /// The program's file name. `None` if Windows won't tell, which happens with
    /// games that protect themselves.
    program: Option<String>,
}

impl Target {
    pub fn new(title: String, window: Window) -> Self {
        let program = window
            .process_name()
            .inspect_err(|error| tracing::warn!(%error, "can't tell which program this is"))
            .ok();
        Self { title, program }
    }

    /// A window of the same program that can be captured, preferably with the same
    /// title. Without a known program, only the title counts.
    pub fn find(&self) -> Option<Window> {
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
                return Some(window);
            }
            same_program.get_or_insert(window);
        }
        same_program
    }
}
