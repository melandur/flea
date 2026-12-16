// display.iconSet "system": a row's freedesktop icon name drawn from the desktop's own icon theme
// in place of Flea's mark. The backend already sends that name on every row, so this is the lookup
// alone: the theme GNOME's setting names, its Inherits chain, then hicolor. A name no theme carries
// answers None and the row keeps its mark.
use iced::widget::{image, svg};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone)]
pub enum Icon {
    Svg(svg::Handle),
    Raster(image::Handle),
}

// One directory an index.theme declares: where it is, the pixel size it holds, and whether its
// files scale. A @2x directory is read as the pixels it really holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Dir {
    pub path: PathBuf,
    pub px: u32,
    pub scalable: bool,
}

// index.theme's own directories and the themes it inherits. Symbolic directories are left out:
// those files are one-colour masks a toolkit recolours, and drawn as they are they come out black.
// Sample input: "[48x48/places]\nSize=48\nContext=Places\nType=Fixed\n"
fn index(root: &Path) -> (Vec<Dir>, Vec<String>) {
    let Ok(body) = std::fs::read_to_string(root.join("index.theme")) else { return (Vec::new(), Vec::new()) };
    let (mut dirs, mut inherits, mut section) = (Vec::<Dir>::new(), Vec::new(), String::new());
    let mut scale = 1;
    let close = |dirs: &mut Vec<Dir>, scale: &mut u32| {
        if let Some(d) = dirs.last_mut() {
            d.px *= *scale;
        }
        *scale = 1;
    };
    for line in body.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            close(&mut dirs, &mut scale);
            section = name.to_string();
            if section != "Icon Theme" && !section.contains("symbolic") {
                dirs.push(Dir { path: root.join(&section), px: 0, scalable: false });
            } else {
                // A placeholder keeps the keys of a skipped section off the directory before it.
                dirs.push(Dir { path: PathBuf::new(), px: 0, scalable: false });
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match (section.as_str(), key.trim()) {
            ("Icon Theme", "Inherits") => inherits = value.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            (_, "Size") => if let Some(d) = dirs.last_mut() { d.px = value.trim().parse().unwrap_or(0) },
            (_, "Scale") => scale = value.trim().parse().unwrap_or(1),
            (_, "Type") => if let Some(d) = dirs.last_mut() { d.scalable = value.trim() == "Scalable" },
            _ => {}
        }
    }
    close(&mut dirs, &mut scale);
    dirs.retain(|d| !d.path.as_os_str().is_empty() && d.px > 0);
    (dirs, inherits)
}

// The themes to search, nearest first: the named one wherever a base directory holds it, what it
// inherits, and hicolor last, each theme once.
pub fn chain(bases: &[PathBuf], theme: &str) -> Vec<Vec<Dir>> {
    let (mut out, mut seen, mut queue) = (Vec::new(), Vec::<String>::new(), vec![theme.to_string()]);
    while !queue.is_empty() {
        let name = queue.remove(0);
        if seen.contains(&name) || name.contains('/') {
            continue;
        }
        seen.push(name.clone());
        let mut dirs = Vec::new();
        for base in bases {
            let (found, inherits) = index(&base.join(&name));
            dirs.extend(found);
            queue.extend(inherits);
        }
        out.push(dirs);
        if queue.is_empty() && !seen.iter().any(|s| s == "hicolor") {
            queue.push("hicolor".into());
        }
    }
    out
}

// The file for one exact name: the first theme that has it at all decides, and inside it a scalable
// file wins, then the smallest raster at least as large as asked, then the largest there is.
fn file_for(themes: &[Vec<Dir>], name: &str, want: u32) -> Option<PathBuf> {
    for dirs in themes {
        let mut best: Option<(u8, u32, PathBuf)> = None;
        for d in dirs {
            let Some(path) = ["svg", "png"].iter().map(|e| d.path.join(format!("{name}.{e}"))).find(|p| p.is_file()) else { continue };
            // Lower sorts first: scalable, then large enough by how little it overshoots, then the rest.
            let rank = if d.scalable { (0, 0) } else if d.px >= want { (1, d.px) } else { (2, u32::MAX - d.px) };
            if best.as_ref().is_none_or(|(k, n, _)| rank < (*k, *n)) {
                best = Some((rank.0, rank.1, path));
            }
        }
        if let Some((_, _, path)) = best {
            return Some(path);
        }
    }
    None
}

// The icon naming spec's own fallback: a name nothing carries is tried again without its last
// dash-separated part, so x-office-spreadsheet falls back to x-office.
pub fn resolve(themes: &[Vec<Dir>], name: &str, want: u32) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') || name.contains('\0') {
        return None;
    }
    let mut name = name;
    loop {
        if let Some(found) = file_for(themes, name, want) {
            return Some(found);
        }
        name = &name[..name.rfind('-')?];
    }
}

fn bases() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut out = vec![data.join("icons"), home.join(".icons")];
    out.extend(shared.split(':').filter(|s| !s.is_empty()).map(|s| Path::new(s).join("icons")));
    out
}

// The desktop's icon theme: GNOME's setting, which gsettings prints quoted, or hicolor without it.
fn theme_name() -> String {
    let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "icon-theme"]).output().ok();
    let name = out.filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_string());
    name.filter(|n| !n.is_empty()).unwrap_or_else(|| "hicolor".into())
}

static THEMES: OnceLock<Vec<Vec<Dir>>> = OnceLock::new();

thread_local! {
    // One handle per name and size class, a miss included, so a row asks the disk once.
    static ICONS: RefCell<HashMap<(String, bool), Option<Icon>>> = RefCell::new(HashMap::new());
}

// A row's icon from the desktop theme: `big` is a grid tile, anything else a 23 px slot drawn at up
// to twice that on a scaled output.
pub fn icon(name: &str, big: bool) -> Option<Icon> {
    ICONS.with(|cache| {
        if let Some(hit) = cache.borrow().get(&(name.to_string(), big)) {
            return hit.clone();
        }
        let themes = THEMES.get_or_init(|| chain(&bases(), &theme_name()));
        let found = resolve(themes, name, if big { 256 } else { 48 }).map(|path| {
            if path.extension().is_some_and(|e| e == "svg") { Icon::Svg(svg::Handle::from_path(path)) } else { Icon::Raster(image::Handle::from_path(path)) }
        });
        cache.borrow_mut().insert((name.to_string(), big), found.clone());
        found
    })
}

// The theme is read here, at launch and when the setting turns on, so the gsettings call and the
// index files are never paid for inside a frame.
pub fn prime() {
    THEMES.get_or_init(|| chain(&bases(), &theme_name()));
}

// The icon a row draws under display.iconSet "system". A link keeps Flea's link mark whatever it
// points at, the rule marks::glyph_for_row already holds, because the theme's icon is its target's.
pub fn for_row(on: bool, name: &str, mode: u32, big: bool) -> Option<Icon> {
    (on && !crate::format::is_symlink(mode)).then(|| icon(name, big)).flatten()
}

// The widget for one icon at one square size.
pub fn draw<'a, M: 'a>(icon: Icon, px: f32) -> iced::Element<'a, M> {
    match icon {
        Icon::Svg(h) => svg(h).width(px).height(px).into(),
        Icon::Raster(h) => image(h).width(px).height(px).into(),
    }
}

#[cfg(test)]
#[path = "icontheme_tests.rs"]
mod tests;
