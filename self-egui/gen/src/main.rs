//! Writes `self-egui/src/tokens.rs` and `self-egui/DESIGN_SYSTEM_VERSION` from a
//! checkout of SELF: `self-egui-gen <path to systems/self>`.

use std::error::Error;
use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

use serde_json::{Map, Value};

type Tokens = Map<String, Value>;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// `rem` in pixels, before the reader's zoom.
const REM: f64 = 16.0;

const COLORS: &[(&str, &str)] = &[
    ("bg", "The ground everything sits on."),
    ("surface", "Sheets on the ground."),
    ("surface-2", "A step up from a sheet: secondary buttons, hover."),
    ("room", "Header, sidebar and footer."),
    ("border", "Hairlines."),
    ("border-strong", "Hairlines that have to be seen."),
    ("text", "Text."),
    ("text-muted", "Labels and metadata."),
    ("accent", "Selection, focus and the main action."),
    ("accent-hover", "`accent` under the pointer."),
    ("accent-contrast", "Text on `accent`."),
    ("success", "Good."),
    ("warning", "Needs attention."),
    ("danger", "Bad."),
    ("brand", "A mark of identity, never text or state."),
    ("brand-haze", "\"hazy\" and \"://\" in the wordmark."),
    ("shadow-pop", "Under a floating layer."),
];

const DENSITY: &[(&str, &str)] = &[
    ("size-type-base", "Running text."),
    ("line-height-type-base", "Line height of paragraphs, times the size."),
    ("size-radius-card", "Corners of containers."),
    ("size-rail-edge", "Width of a notice's rail as its edge."),
    ("size-rail-bar", "Width of a notice's rail as a separate bar."),
    ("size-notice-start", "Padding at the start of a notice."),
];

const NUMBERS: &[&str] = &[
    "size-type-meta",
    "size-type-small",
    "size-type-body",
    "size-type-prose",
    "size-type-title",
    "size-type-display",
    "line-height-type-meta",
    "line-height-type-small",
    "line-height-type-body",
    "line-height-type-prose",
    "line-height-type-title",
    "line-height-type-display",
    "size-space",
    "size-radius-ctl",
    "size-control-h",
    "size-rail",
    "opacity-disabled",
    "opacity-faded",
    "duration-fast",
    "duration-enter",
];

fn main() -> Result<()> {
    let source = env::args().nth(1).ok_or("usage: self-egui-gen <path to systems/self>")?;
    let source = Path::new(&source);
    let version = fs::read_to_string(source.join("VERSION"))?;
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    fs::write(target.join("src/tokens.rs"), generate(source, version.trim())?)?;
    fs::write(target.join("DESIGN_SYSTEM_VERSION"), format!("{}\n", version.trim()))?;
    Ok(())
}

fn generate(source: &Path, version: &str) -> Result<String> {
    let base = read(&source.join("tokens.json"))?;
    let with = |name: &str| -> Result<Tokens> {
        let mut tokens = base.clone();
        tokens.extend(read(&source.join("tokens").join(name))?);
        Ok(tokens)
    };

    let mut code = format!(
        "//! SELF {version}, written by `self-egui/gen`. Don't edit it by hand.\n\n\
         use egui::Color32;\n\n\
         #[derive(Clone, Copy, Debug, PartialEq, Eq)]\npub struct Colors {{\n"
    );
    for (name, description) in COLORS {
        writeln!(code, "    /// {description}\n    pub {}: Color32,", snake(name))?;
    }
    code.push_str("}\n");
    for (constant, file) in [("LIGHT", "light.json"), ("DARK", "dark.json")] {
        let tokens = with(file)?;
        writeln!(code, "\npub const {constant}: Colors = Colors {{")?;
        for (name, _) in COLORS {
            let color = color(&tokens, &format!("color-{name}"))?;
            writeln!(code, "    {}: {color},", snake(name))?;
        }
        code.push_str("};\n");
    }

    code.push_str("\n#[derive(Clone, Copy, Debug, PartialEq)]\npub struct Density {\n");
    for (name, description) in DENSITY {
        writeln!(code, "    /// {description}\n    pub {}: f32,", snake(name))?;
    }
    code.push_str("}\n");
    for (constant, file) in [("COMPACT", "compact.json"), ("ROOMY", "roomy.json")] {
        let tokens = with(file)?;
        writeln!(code, "\npub const {constant}: Density = Density {{")?;
        for (name, _) in DENSITY {
            writeln!(code, "    {}: {:?},", snake(name), number(&tokens, name)?)?;
        }
        code.push_str("};\n");
    }

    code.push_str("\n// Sizes are in points and durations in seconds.\n");
    for name in NUMBERS {
        let constant = snake(name).to_uppercase();
        writeln!(code, "pub const {constant}: f32 = {:?};", number(&base, name)?)?;
    }
    Ok(code)
}

fn read(path: &Path) -> Result<Tokens> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(serde_json::from_str(&text)?)
}

/// A token's value, through any aliases such as `"{color-bg}"`.
fn value<'a>(tokens: &'a Tokens, name: &str) -> Result<&'a Value> {
    let mut name = name;
    // Longer than any chain, so a loop ends too.
    for _ in 0..16 {
        let value = tokens.get(name).ok_or_else(|| format!("there is no token {name}"))?;
        let value = value.get("$value").ok_or_else(|| format!("{name} has no value"))?;
        match value.as_str().and_then(|text| text.strip_prefix('{')?.strip_suffix('}')) {
            Some(alias) => name = alias,
            None => return Ok(value),
        }
    }
    Err(format!("{name} refers to itself").into())
}

fn color(tokens: &Tokens, name: &str) -> Result<String> {
    let value = value(tokens, name)?;
    let hex = value["hex"].as_str().and_then(|hex| hex.strip_prefix('#'));
    let hex = hex.filter(|hex| hex.len() == 6).ok_or_else(|| format!("{name} has no hex"))?;
    let rgb = u32::from_str_radix(hex, 16)?;
    let [_, red, green, blue] = rgb.to_be_bytes();
    let alpha = value["alpha"].as_f64().unwrap_or(1.0);
    if alpha >= 1.0 {
        return Ok(format!("Color32::from_rgb({red}, {green}, {blue})"));
    }
    if rgb != 0 {
        return Err(format!("{name}: only black can be see-through here").into());
    }
    Ok(format!("Color32::from_black_alpha({})", (alpha * 255.0).round() as u8))
}

fn number(tokens: &Tokens, name: &str) -> Result<f32> {
    let value = value(tokens, name)?;
    let number = value.as_f64().or_else(|| value["value"].as_f64());
    let number = number.ok_or_else(|| format!("{name} isn't a number"))?;
    let scale = match value["unit"].as_str() {
        Some("rem") => REM,
        Some("ms") => 0.001,
        Some("px") | None => 1.0,
        Some(unit) => return Err(format!("{name}: unknown unit {unit}").into()),
    };
    Ok((number * scale) as f32)
}

fn snake(name: &str) -> String {
    name.replace('-', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Tokens {
        serde_json::from_str(
            r##"{
                "a": {"$value": "{b}"}, "b": {"$value": {"value": 0.75, "unit": "rem"}},
                "fast": {"$value": {"value": 120, "unit": "ms"}},
                "loop": {"$value": "{loop}"},
                "ink": {"$value": {"components": [0, 0, 0], "hex": "#060809"}},
                "shade": {"$value": {"components": [0, 0, 0], "alpha": 0.6, "hex": "#000000"}}
            }"##,
        )
        .unwrap()
    }

    #[test]
    fn follows_aliases_and_converts_units() {
        assert_eq!(number(&tokens(), "a").unwrap(), 12.0);
        assert_eq!(number(&tokens(), "fast").unwrap(), 0.12);
        assert!(number(&tokens(), "loop").is_err());
        assert!(number(&tokens(), "missing").is_err());
    }

    #[test]
    fn reads_colors() {
        assert_eq!(color(&tokens(), "ink").unwrap(), "Color32::from_rgb(6, 8, 9)");
        assert_eq!(color(&tokens(), "shade").unwrap(), "Color32::from_black_alpha(153)");
    }
}
