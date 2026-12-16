// The row mark: ui/js/Icons.js picks it and ui/Glyph.qml draws it. Lucide on a 24-unit grid at
// stroke 2, the Omarchy cut of square caps and mitered joins, tinted with one palette colour. The
// paths, families and colours come from tables build.rs generates; see that file's header.
use crate::format::is_symlink;
use iced::widget::svg;
use iced::Color;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::tables;

fn find(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| table[i].1)
}

pub const FALLBACK: &str = "file";

// Icons.js GLYPHS: the backend's freedesktop icon name to a mark.
pub fn glyph_for(icon: &str) -> &'static str {
    match icon {
        "folder" | "inode-directory" => "folder",
        "text-x-generic" | "text-plain" | "x-office-document" => "file-text",
        "text-x-script" | "text-html" | "application-xml" => "code",
        "image-x-generic" => "image",
        "video-x-generic" => "film",
        "audio-x-generic" => "music",
        "package-x-generic" => "archive",
        "font-x-generic" => "type",
        "application-x-executable" => "terminal",
        "x-office-spreadsheet" => "table",
        "x-office-presentation" => "presentation",
        _ => FALLBACK,
    }
}

// FileTypes.extensions: every suffix after a dot, longest first; a dotfile's own dot is not one.
fn extensions(lower: &str) -> impl Iterator<Item = &str> {
    let bytes = lower.as_bytes();
    (1..bytes.len().saturating_sub(1)).filter(move |&i| bytes[i] == b'.').map(move |i| &lower[i + 1..])
}

// FileTypes.markFor: an exact name first, then the longest extension a family claims.
pub fn mark_for(name: &str, is_dir: bool) -> Option<&'static str> {
    if is_dir {
        return None;
    }
    let lower = name.to_lowercase();
    find(tables::NAME_MARKS, &lower).or_else(|| extensions(&lower).find_map(|e| find(tables::EXT_MARKS, e)))
}

// Icons.glyphForRow: a link keeps the link mark whatever it points at; the filetype tier only when on.
pub fn glyph_for_row(icon: &str, mode: u32, name: &str, is_dir: bool, file_types: bool) -> &'static str {
    if is_symlink(mode) {
        return "symlink";
    }
    if file_types {
        if let Some(m) = mark_for(name, is_dir) {
            return m;
        }
    }
    glyph_for(icon)
}

fn hex(s: &str) -> Option<Color> {
    let n = u32::from_str_radix(s.strip_prefix('#')?, 16).ok()?;
    Some(Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

// FileTypes.rowColor: a directory reads the dirs table, a file its exact name then its extensions;
// a symlink takes the theme's own colour and never a vendored one.
pub fn row_colour(name: &str, mode: u32, is_dir: bool) -> Option<Color> {
    if is_symlink(mode) {
        return None;
    }
    let lower = name.to_lowercase();
    let found = if is_dir {
        find(tables::DIR_COLOURS, &lower)
    } else {
        find(tables::NAME_COLOURS, &lower).or_else(|| extensions(&lower).find_map(|e| find(tables::EXT_COLOURS, e)))
    };
    found.and_then(hex)
}

pub fn path_for(mark: &str) -> &'static str {
    find(tables::PATHS, mark).or_else(|| find(tables::PATHS, FALLBACK)).unwrap_or("")
}

// Glyph.qml's Hyprland-aware icons: round caps and joins while the setting is on and Hyprland rounds
// its windows (Style.cornerRadius, decoration:rounding, read once at launch), square otherwise.
static WANT_ROUND: AtomicBool = AtomicBool::new(false);
static WINDOWS_ROUNDED: AtomicBool = AtomicBool::new(false);

pub fn set_round(want: bool) {
    WANT_ROUND.store(want, Ordering::Relaxed);
}

// hyprctl -j getoption decoration:rounding answers {"int": N, ...}; no Hyprland reads as square.
pub fn read_rounding() {
    let out = std::process::Command::new("hyprctl").args(["-j", "getoption", "decoration:rounding"]).output().ok();
    let n = out.and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()).and_then(|v| v.get("int")?.as_i64()).unwrap_or(0);
    WINDOWS_ROUNDED.store(n > 0, Ordering::Relaxed);
}

// display.iconSize and display.iconWeight, held as tenths so one atomic carries each: the size a
// row's mark is drawn at and the stroke on the 24-unit grid. Medium and regular are what shipped.
static SIZE_TENTHS: AtomicU32 = AtomicU32::new(174);
static STROKE_TENTHS: AtomicU32 = AtomicU32::new(20);

pub fn set_look(size: &str, weight: &str) {
    SIZE_TENTHS.store(match size { "small" => 140, "large" => 210, _ => 174 }, Ordering::Relaxed);
    STROKE_TENTHS.store(match weight { "light" => 15, "bold" => 26, _ => 20 }, Ordering::Relaxed);
}

// The size a row's mark is drawn at; the chrome's own marks keep metrics::MARK.
pub fn size() -> f32 {
    SIZE_TENTHS.load(Ordering::Relaxed) as f32 / 10.0
}

fn round() -> bool {
    WANT_ROUND.load(Ordering::Relaxed) && WINDOWS_ROUNDED.load(Ordering::Relaxed)
}

thread_local! {
    // One handle per mark and colour, so iced's raster cache keys on the same handle every frame:
    // a new handle each frame would rasterise the same mark again, row after row.
    static HANDLES: RefCell<HashMap<(&'static str, [u8; 4], bool, u32), svg::Handle>> = RefCell::new(HashMap::new());
}

// A folder is the one mark drawn filled, a soft wash of its own ink under the outline, so a
// directory reads apart from a file before the shape is read; asked for on 2026-12-16.
const FOLDER_WASH: &str = "0.3";

// One lucide mark as an SVG document: the Omarchy cut of square caps and mitered joins, or round
// ones under Hyprland-aware icons.
pub fn svg_doc(mark: &str, rgb: [u8; 3], round: bool, stroke_tenths: u32) -> String {
    let [r, g, b] = rgb;
    let ink = format!("#{r:02x}{g:02x}{b:02x}");
    let (cap, join) = if round { ("round", "round") } else { ("square", "miter") };
    let fill = if mark == "folder" { format!(r#"fill="{ink}" fill-opacity="{FOLDER_WASH}""#) } else { r#"fill="none""#.to_string() };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {fill} stroke="{ink}" stroke-width="{}" stroke-linecap="{cap}" stroke-linejoin="{join}"><path d="{}"/></svg>"##,
        stroke_tenths as f32 / 10.0,
        path_for(mark)
    )
}

pub fn handle(mark: &'static str, colour: Color) -> svg::Handle {
    let rgba = colour.into_rgba8();
    let round = round();
    let stroke = STROKE_TENTHS.load(Ordering::Relaxed);
    HANDLES.with(|h| {
        h.borrow_mut()
            .entry((mark, rgba, round, stroke))
            .or_insert_with(|| {
                let [r, g, b, _] = rgba;
                if let Some(doc) = crate::brands::svg(mark, &format!("#{r:02x}{g:02x}{b:02x}")) {
                    return svg::Handle::from_memory(doc.into_bytes());
                }
                svg::Handle::from_memory(svg_doc(mark, [r, g, b], round, stroke).into_bytes())
            })
            .clone()
    })
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
