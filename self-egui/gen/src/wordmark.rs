use std::fmt::Write;

use serde_json::Value;

use crate::{Result, Tokens};

const CURVE_STEPS: u8 = 6;

type Point = (f64, f64);

pub fn generate(drawing: &Tokens) -> Result<String> {
    let mut code = String::from(
        "pub type Contours = &'static [&'static [(f32, f32)]];\n\n\
         pub struct Glyph {\n    pub letter: char,\n    pub advance: f32,\n    pub contours: Contours,\n}\n",
    );
    let part = |name: &str| drawing.get(name).ok_or_else(|| format!("wordmark.json has no {name}"));
    let (space, scheme, caret) = (part("box")?, part("scheme")?, part("caret")?);
    for (name, value) in [
        ("TOP", &space["top"]),
        ("HEIGHT", &space["height"]),
        ("SCHEME_BEFORE", &scheme["before"]),
        ("SCHEME_ADVANCE", &scheme["advance"]),
        ("WORD_GAP", part("word-gap")?),
        ("CARET_BEFORE", &caret["before"]),
        ("CARET_ADVANCE", &caret["advance"]),
    ] {
        writeln!(code, "pub const {name}: f32 = {:?};", number(value)?)?;
    }
    for (name, path) in [
        ("SCHEME", &scheme["shapes"]["scheme"]),
        ("SCHEME_END", &scheme["shapes"]["scheme-end"]),
        ("CARET", &caret["shape"]),
    ] {
        let contours = contours(text(path)?)?;
        writeln!(code, "#[rustfmt::skip]\npub const {name}: Contours = {};", list(&contours))?;
    }

    code.push_str("#[rustfmt::skip]\npub const KERNING: &[(&str, f32)] = &[\n");
    for (pair, value) in part("kerning")?.as_object().ok_or("kerning isn't an object")? {
        writeln!(code, "    ({pair:?}, {:?}),", number(value)?)?;
    }
    code.push_str("];\n#[rustfmt::skip]\npub const GLYPHS: &[Glyph] = &[\n");
    for (letter, glyph) in part("glyphs")?.as_object().ok_or("glyphs isn't an object")? {
        let letter = letter.chars().next().ok_or("a glyph has no letter")?;
        let advance = number(&glyph["advance"])?;
        let contours = list(&contours(text(&glyph["d"])?)?);
        writeln!(
            code,
            "    Glyph {{ letter: {letter:?}, advance: {advance:?}, contours: {contours} }},"
        )?;
    }
    code.push_str("];\n");
    Ok(code)
}

fn number(value: &Value) -> Result<f32> {
    Ok(value.as_f64().ok_or_else(|| format!("not a number: {value}"))? as f32)
}

fn text(value: &Value) -> Result<&str> {
    Ok(value.as_str().ok_or_else(|| format!("not text: {value}"))?)
}

fn list(contours: &[Vec<Point>]) -> String {
    let contour = |points: &Vec<Point>| {
        let points: Vec<_> =
            points.iter().map(|(x, y)| format!("({:?}, {:?})", rounded(*x), rounded(*y))).collect();
        format!("&[{}]", points.join(", "))
    };
    format!("&[{}]", contours.iter().map(contour).collect::<Vec<_>>().join(", "))
}

fn rounded(value: f64) -> f64 {
    (value * 100.0).round() / 100.0 + 0.0
}

fn contours(path: &str) -> Result<Vec<Vec<Point>>> {
    let mut contours: Vec<Vec<Point>> = Vec::new();
    let (mut x, mut y) = (0.0, 0.0);
    for (command, numbers) in commands(path)? {
        let size = match command {
            'M' | 'l' => 2,
            'h' | 'v' => 1,
            'q' => 4,
            'z' => continue,
            _ => return Err(format!("a wordmark shape uses the path command {command}").into()),
        };
        if numbers.is_empty() || numbers.len() % size != 0 {
            return Err(format!("the path command {command} has {} numbers", numbers.len()).into());
        }
        if command == 'M' {
            contours.push(Vec::new());
            (x, y) = (0.0, 0.0);
        }
        let contour = contours.last_mut().ok_or("a wordmark shape doesn't start with M")?;
        for step in numbers.chunks(size) {
            let from = (x, y);
            match *step {
                [dx, dy] => (x, y) = (x + dx, y + dy),
                [along] if command == 'h' => x += along,
                [along] => y += along,
                [cx, cy, dx, dy] => {
                    for part in 1..CURVE_STEPS {
                        let t = f64::from(part) / f64::from(CURVE_STEPS);
                        let (bend, end) = (2.0 * t * (1.0 - t), t * t);
                        contour
                            .push((from.0 + bend * cx + end * dx, from.1 + bend * cy + end * dy));
                    }
                    (x, y) = (x + dx, y + dy);
                }
                _ => {}
            }
            contour.push((x, y));
        }
    }
    Ok(contours)
}

fn commands(path: &str) -> Result<Vec<(char, Vec<f64>)>> {
    let mut commands: Vec<(char, Vec<f64>)> = Vec::new();
    let mut rest = path.trim_start();
    while let Some(first) = rest.chars().next() {
        if first.is_ascii_alphabetic() {
            commands.push((first, Vec::new()));
            rest = &rest[1..];
        } else {
            let end = number_end(rest);
            let number = rest[..end].parse().map_err(|_| format!("not a number: {rest}"))?;
            commands.last_mut().ok_or("a wordmark shape starts with a number")?.1.push(number);
            rest = &rest[end..];
        }
        rest = rest.trim_start_matches([' ', ',']);
    }
    Ok(commands)
}

fn number_end(text: &str) -> usize {
    let mut has_point = false;
    let ends = |(index, letter): (usize, char)| match letter {
        '-' => index > 0,
        '.' => std::mem::replace(&mut has_point, true),
        _ => !letter.is_ascii_digit(),
    };
    text.char_indices().position(ends).unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_written_without_spaces() {
        let read = commands("M.6-11h8.3q.6 0 .6.6z").unwrap();
        let expected = [
            ('M', vec![0.6, -11.0]),
            ('h', vec![8.3]),
            ('q', vec![0.6, 0.0, 0.6, 0.6]),
            ('z', vec![]),
        ];
        assert_eq!(read, expected);
    }

    #[test]
    fn follows_lines_and_curves() {
        let square = contours("M0 0h42v8h-42z").unwrap();
        assert_eq!(square, [[(0.0, 0.0), (42.0, 0.0), (42.0, 8.0), (0.0, 8.0)]]);
        let curve = &contours("M10 10q10 0 10 10z").unwrap()[0];
        assert_eq!(curve.len(), 1 + usize::from(CURVE_STEPS));
        assert_eq!(curve[3], (17.5, 12.5));
        assert_eq!(curve.last(), Some(&(20.0, 20.0)));
        assert!(contours("M0 0c1 1 2 2 3 3z").is_err());
        assert!(contours("M0 0h").is_err());
    }
}
