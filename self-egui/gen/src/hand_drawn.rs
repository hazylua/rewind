use std::fmt::Write;

use serde_json::Value;

use crate::{Result, Tokens};

type Point = (f64, f64);
type Slice = (f64, f64, f64);

#[derive(Clone, Copy)]
enum Runs {
    Across,
    Down,
}

pub fn generate(drawings: &Tokens) -> Result<String> {
    let mut code = String::from(
        "pub struct Slice {\n    pub along: f32,\n    pub from: f32,\n    pub to: f32,\n}\n\n\
         pub type Line = &'static [Slice];\n\n\
         const fn slice(along: f32, from: f32, to: f32) -> Slice {\n    Slice { along, from, to }\n}\n\n",
    );
    let art = &drawings["art"];
    let length = |value: &Value| value.as_f64().ok_or_else(|| format!("not a length: {value}"));
    writeln!(code, "pub const EDGE_LENGTH: f32 = {:?};", length(&art["edge"]["height"])?)?;
    writeln!(code, "pub const DIVIDER_LENGTH: f32 = {:?};", length(&art["divider"]["width"])?)?;
    let focus = &drawings["focus"];
    writeln!(code, "pub const BOX_WIDTH: f32 = {:?};", length(&focus["length"][0])?)?;
    writeln!(code, "pub const BOX_HEIGHT: f32 = {:?};", length(&focus["length"][1])?)?;
    for (name, drawing, runs) in [
        ("EDGE", &art["edge"], Runs::Down),
        ("EDGE_SHADOW", &art["edge-shadow"], Runs::Down),
        ("DIVIDER", &art["divider"], Runs::Across),
    ] {
        let line = list(&slices(&drawing["path"], runs)?);
        writeln!(code, "#[rustfmt::skip]\npub const {name}: Line = {line};")?;
    }
    let boxes = focus["boxes"].as_array().ok_or("focus has no boxes")?;
    code.push_str("\npub struct FocusBox {\n    pub top: Line,\n    pub end: Line,\n    pub bottom: Line,\n    pub start: Line,\n}\n\n");
    writeln!(code, "#[rustfmt::skip]\npub const FOCUS_BOXES: [FocusBox; {}] = [", boxes.len())?;
    for strokes in boxes {
        code.push_str("    FocusBox {\n");
        for (side, runs) in [
            ("top", Runs::Across),
            ("end", Runs::Down),
            ("bottom", Runs::Across),
            ("start", Runs::Down),
        ] {
            writeln!(code, "        {side}: {},", list(&slices(&strokes[side], runs)?))?;
        }
        code.push_str("    },\n");
    }
    code.push_str("];\n");
    Ok(code)
}

fn list(slices: &[Slice]) -> String {
    let slices: Vec<_> = slices
        .iter()
        .map(|(along, from, to)| {
            format!("slice({:?}, {:?}, {:?})", rounded(*along), rounded(*from), rounded(*to))
        })
        .collect();
    format!("&[{}]", slices.join(", "))
}

fn rounded(value: f64) -> f64 {
    (value * 10.0).round() / 10.0 + 0.0
}

fn slices(path: &Value, runs: Runs) -> Result<Vec<Slice>> {
    let path = path.as_str().ok_or("a line has no path")?;
    let outline = outline(path)?;
    let outline: Vec<Point> = outline
        .into_iter()
        .map(|(x, y)| match runs {
            Runs::Across => (x, y),
            Runs::Down => (y, x),
        })
        .collect();
    let mut stops: Vec<f64> = outline.iter().map(|(along, _)| *along).collect();
    stops.sort_by(f64::total_cmp);
    stops.dedup();
    Ok(stops.into_iter().map(|along| cut(&outline, along)).collect())
}

fn cut(outline: &[Point], at: f64) -> Slice {
    let next = outline.iter().cycle().skip(1);
    let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
    for (a, b) in outline.iter().zip(next) {
        let (first, last) = if a.0 <= b.0 { (a, b) } else { (b, a) };
        if at < first.0 || at > last.0 {
            continue;
        }
        let length = last.0 - first.0;
        let crossings = if length == 0.0 {
            [first.1, last.1]
        } else {
            [first.1 + (last.1 - first.1) * (at - first.0) / length; 2]
        };
        for across in crossings {
            from = from.min(across);
            to = to.max(across);
        }
    }
    (at, from, to)
}

fn outline(path: &str) -> Result<Vec<Point>> {
    let inside = path.strip_prefix('M').and_then(|path| path.strip_suffix('Z'));
    let inside = inside.ok_or("a line isn't one closed outline")?;
    inside
        .split('L')
        .map(|point| {
            let (x, y) = point.split_once(' ').ok_or_else(|| format!("not a point: {point}"))?;
            Ok((x.trim().parse()?, y.trim().parse()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn cuts_an_outline_where_it_turns() {
        let path = json!("M0 1L4 0L10 1L10 3L0 3Z");
        assert_eq!(
            slices(&path, Runs::Across).unwrap(),
            [(0.0, 1.0, 3.0), (4.0, 0.0, 3.0), (10.0, 1.0, 3.0)]
        );
        assert_eq!(slices(&path, Runs::Down).unwrap()[0], (0.0, 4.0, 4.0));
    }

    #[test]
    fn refuses_what_is_not_one_outline() {
        assert!(slices(&json!("M0 0L1 1ZM2 2L3 3Z"), Runs::Across).is_err());
    }
}
