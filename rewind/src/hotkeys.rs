//! The global hotkey that saves a clip.

use global_hotkey::hotkey::HotKey;
use global_hotkey::{Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

#[derive(Debug, thiserror::Error)]
#[error("The hotkey {keys} can't be used: {source}")]
pub struct HotkeyError {
    keys: String,
    source: Box<dyn std::error::Error + Send + Sync>,
}

/// The hotkey works for as long as this is held.
pub struct Hotkey {
    _manager: GlobalHotKeyManager,
}

/// Whether `keys` is a hotkey, without trying whether it's free.
pub fn is_valid(keys: &str) -> bool {
    keys.parse::<HotKey>().is_ok()
}

/// Calls `on_press` whenever `keys` is pressed, whichever window has the focus.
/// This thread has to handle its window messages for that. There can be only one
/// hotkey at a time.
pub fn register(
    keys: &str,
    on_press: impl Fn() + Send + Sync + 'static,
) -> Result<Hotkey, HotkeyError> {
    let failed = |source| HotkeyError { keys: keys.to_owned(), source };
    let hotkey: HotKey = keys.parse().map_err(|error| failed(Box::new(error)))?;
    let manager = GlobalHotKeyManager::new().map_err(|error| failed(Box::new(error)))?;
    manager.register(hotkey).map_err(|error| match error {
        Error::AlreadyRegistered(_) => failed("another program uses it".into()),
        error => failed(Box::new(error)),
    })?;
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.id() == hotkey.id() && event.state() == HotKeyState::Pressed {
            on_press();
        }
    }));
    Ok(Hotkey { _manager: manager })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_default_and_names_a_bad_hotkey() {
        let default = rewind_core::settings::Settings::default().save_hotkey;
        assert!(is_valid(&default));
        assert!(!is_valid("Ctrl+Nonsense"));
        let error = register("Ctrl+Nonsense", || {}).err().unwrap();
        assert!(error.to_string().contains("Ctrl+Nonsense"), "{error}");
    }
}
