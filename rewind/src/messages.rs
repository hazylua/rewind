use std::collections::HashMap;
use std::sync::LazyLock;

use toml::{Table, Value};

const ENGLISH: &str = include_str!("../locales/en.toml");

static MESSAGES: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| read(ENGLISH).expect("the tests read this file"));

macro_rules! message {
    ($key:literal) => {
        $crate::messages::text($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::messages::filled($key, &[$((stringify!($name), $value.to_string())),+])
    };
}

pub(crate) use message;

pub fn text(key: &'static str) -> &'static str {
    MESSAGES.get(key).map_or(key, String::as_str)
}

pub fn filled(key: &'static str, values: &[(&str, String)]) -> String {
    let count = values.iter().find(|(name, _)| *name == "count");
    let plural = count.and_then(|(_, count)| {
        let form = if count == "1" { "one" } else { "other" };
        MESSAGES.get(&format!("{key}.{form}"))
    });
    fill(plural.map_or_else(|| text(key), String::as_str), values)
}

fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, name, after)) = next_placeholder(rest) {
        filled.push_str(before);
        match values.iter().find(|(given, _)| *given == name) {
            Some((_, value)) => filled.push_str(value),
            None => filled.push_str(&format!("{{{name}}}")),
        }
        rest = after;
    }
    filled.push_str(rest);
    filled
}

fn next_placeholder(text: &str) -> Option<(&str, &str, &str)> {
    let (before, opened) = text.split_once('{')?;
    let (name, after) = opened.split_once('}')?;
    Some((before, name, after))
}

fn read(file: &str) -> Result<HashMap<String, String>, toml::de::Error> {
    let mut messages = HashMap::new();
    flatten("", toml::from_str(file)?, &mut messages);
    Ok(messages)
}

fn flatten(prefix: &str, table: Table, messages: &mut HashMap<String, String>) {
    for (name, value) in table {
        match value {
            Value::Table(table) => flatten(&format!("{prefix}{name}."), table, messages),
            Value::String(text) => {
                messages.insert(format!("{prefix}{name}"), text);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
