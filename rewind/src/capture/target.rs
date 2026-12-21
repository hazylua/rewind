use windows_capture::window::{self, Window};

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
