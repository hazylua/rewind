const LONGEST: usize = 80;
const DATE_AND_TIME: &str = "0000-00-00 00.00.00";

pub fn from_title(title: &str) -> String {
    let allowed = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
    let name: String = title.chars().filter(|c| allowed(*c)).take(LONGEST).collect();
    name.trim().to_owned()
}

pub fn title_in(name: &str) -> Option<&str> {
    let name = without_number(name);
    let split = name.len().checked_sub(DATE_AND_TIME.len())?;
    let (title, date_and_time) = (name.get(..split)?, name.get(split..)?);
    let matches = |(found, pattern): (u8, u8)| match pattern {
        b'0' => found.is_ascii_digit(),
        _ => found == pattern,
    };
    let is_dated = date_and_time.bytes().zip(DATE_AND_TIME.bytes()).all(matches);
    title.strip_suffix(' ').filter(|title| is_dated && !title.is_empty())
}

fn without_number(name: &str) -> &str {
    let number = |name: &str| {
        let (before, number) = name.strip_suffix(')')?.rsplit_once(" (")?;
        let is_number = !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit());
        is_number.then_some(before.len())
    };
    number(name).map_or(name, |end| &name[..end])
}

pub fn without_title<'a>(name: &'a str, title: &str) -> &'a str {
    let rest = name.strip_prefix(&from_title(title)).and_then(|rest| rest.strip_prefix(' '));
    rest.map(str::trim_start).filter(|rest| !rest.is_empty()).unwrap_or(name)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Group<'a, T> {
    pub title: Option<&'a str>,
    pub clips: Vec<&'a T>,
}

pub fn by_title<T>(clips: &[T], title_of: impl Fn(&T) -> Option<&str>) -> Vec<Group<'_, T>> {
    let same = |a: Option<&str>, b: Option<&str>| a.map(from_title) == b.map(from_title);
    let mut groups: Vec<Group<'_, T>> = Vec::new();
    for clip in clips {
        let title = title_of(clip);
        match groups.iter_mut().find(|group| same(group.title, title)) {
            Some(group) => group.clips.push(clip),
            None => groups.push(Group { title, clips: vec![clip] }),
        }
    }
    groups.sort_by_key(|group| group.title.is_none());
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_file_names_windows_accepts() {
        assert_eq!(from_title("Game: The \"Best\" / Part 2?"), "Game The Best  Part 2");
        assert_eq!(from_title(" ??? "), "");
        assert_eq!(from_title(&"é".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn finds_the_title_in_a_name_from_rewind() {
        let title = Some("Path of Exile 2");
        assert_eq!(title_in("Path of Exile 2 2026-12-21 10.26.50"), title);
        assert_eq!(title_in("Path of Exile 2 2026-12-21 10.26.50 (2)"), title);
        assert_eq!(title_in("Jogo é 2026-12-21 10.26.50"), Some("Jogo é"));
        for other in [
            "",
            "Boss fight",
            "2026-12-21 10.26.50",
            " 2026-12-21 10.26.50",
            "Game 2026-12-21 10:26:50",
            "Game2026-12-21 10.26.50",
            "Game 2026-12-21 10.26.50 (b)",
            "Game 2026-12-21 10.26.50 ()",
            "ééééééééééééééé",
        ] {
            assert_eq!(title_in(other), None, "{other}");
        }
    }

    #[test]
    fn leaves_the_title_out_of_a_name() {
        let dated = "Game Part 2 2026-12-21 10.26.50";
        assert_eq!(without_title(dated, "Game: Part 2"), "2026-12-21 10.26.50");
        assert_eq!(without_title("Game Part 2 boss", "Game: Part 2"), "boss");
        assert_eq!(without_title("Game Part 2", "Game: Part 2"), "Game Part 2");
        assert_eq!(without_title("Game Part 22", "Game: Part 2"), "Game Part 22");
        assert_eq!(without_title("Boss", "Game: Part 2"), "Boss");
    }

    #[test]
    fn groups_clips_in_the_order_of_their_newest_clip() {
        let clips = [
            ("holiday", None),
            ("b2", Some("B: The Game")),
            ("a2", Some("A")),
            ("b1", Some("B The Game")),
            ("a1", Some("A")),
        ];
        let groups = by_title(&clips, |clip| clip.1);
        let found: Vec<(Option<&str>, Vec<&str>)> = groups
            .iter()
            .map(|group| (group.title, group.clips.iter().map(|clip| clip.0).collect()))
            .collect();
        assert_eq!(
            found,
            [
                (Some("B: The Game"), vec!["b2", "b1"]),
                (Some("A"), vec!["a2", "a1"]),
                (None, vec!["holiday"]),
            ]
        );
        assert!(by_title(&clips[..0], |clip| clip.1).is_empty());
    }
}
