use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::*;

#[derive(Debug)]
struct Use {
    key: String,
    values: BTreeSet<String>,
}

fn uses_below(folder: &Path, uses: &mut Vec<Use>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            uses_below(&path, uses);
        } else if path.extension().is_some_and(|ending| ending == "rs") {
            uses_in(&fs::read_to_string(&path).unwrap(), uses);
        }
    }
}

fn uses_in(code: &str, uses: &mut Vec<Use>) {
    for call in code.split(concat!("message", "!(")).skip(1) {
        let Some(after_quote) = call.trim_start().strip_prefix('"') else { continue };
        let (key, rest) = after_quote.split_once('"').unwrap();
        uses.push(Use { key: key.to_owned(), values: names_of_values(rest) });
    }
}

fn names_of_values(rest: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let (mut depth, mut argument) = (0, String::new());
    for c in rest.chars() {
        match c {
            ')' if depth == 0 => break,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => names.extend(name_of(&std::mem::take(&mut argument))),
            _ if depth == 0 => argument.push(c),
            _ => {}
        }
    }
    names.extend(name_of(&argument));
    names
}

fn name_of(argument: &str) -> Option<String> {
    argument.split_once('=').map(|(name, _)| name.trim().to_owned())
}

fn placeholders(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some((_, name, after)) = next_placeholder(rest) {
        names.insert(name.to_owned());
        rest = after;
    }
    names
}

fn forms_of(key: &str) -> Vec<String> {
    let plural = [format!("{key}.one"), format!("{key}.other")];
    if plural.iter().all(|form| MESSAGES.contains_key(form)) {
        plural.into()
    } else {
        vec![key.to_owned()]
    }
}

#[test]
fn the_code_and_the_file_have_the_same_messages() {
    let mut uses = Vec::new();
    uses_below(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut uses);
    let mut unused: BTreeSet<&String> = MESSAGES.keys().collect();
    for Use { key, values } in &uses {
        for form in forms_of(key) {
            let text = MESSAGES.get(&form).unwrap_or_else(|| panic!("{form} isn't in en.toml"));
            assert_eq!(placeholders(text), *values, "the values of {form}");
            unused.remove(&form);
        }
    }
    assert!(unused.is_empty(), "nothing uses {unused:?}");
}

#[test]
fn finds_the_values_a_call_passes() {
    let mut uses = Vec::new();
    let call = concat!("message", "!(\n \"a.b\",\n one = f(x, y = 2),\n two = z,\n), three = 4");
    uses_in(call, &mut uses);
    assert_eq!(uses[0].key, "a.b");
    assert_eq!(uses[0].values, BTreeSet::from(["one".to_owned(), "two".to_owned()]));
}

#[test]
fn a_value_with_braces_is_left_alone() {
    let values = [("title", "{length}".to_owned()), ("length", "1:10".to_owned())];
    assert_eq!(fill("{length} of {title}", &values), "1:10 of {length}");
}

#[test]
fn the_count_chooses_the_plural() {
    assert_eq!(message!("clips.daysAgo", count = 1), "1 day ago");
    assert_eq!(message!("clips.daysAgo", count = 2), "2 days ago");
}
