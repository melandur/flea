use super::*;
use std::fs;

fn theme(root: &Path, name: &str, index: &str, files: &[&str]) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("index.theme"), index).unwrap();
    for f in files {
        let path = dir.join(f);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }
}

fn fixture(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("flea-icontheme-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    theme(
        &root,
        "Mine",
        "[Icon Theme]\nName=Mine\nInherits=Parent\nDirectories=16x16/places,48x48/places,48x48@2/places,scalable/mimetypes,symbolic/places\n\n[16x16/places]\nSize=16\nType=Fixed\n\n[48x48/places]\nSize=48\nType=Fixed\n\n[48x48@2/places]\nSize=48\nScale=2\nType=Fixed\n\n[scalable/mimetypes]\nSize=128\nType=Scalable\n\n[symbolic/places]\nSize=16\nType=Scalable\n",
        &["16x16/places/folder.png", "48x48/places/folder.png", "48x48@2/places/folder.png", "scalable/mimetypes/text-x-generic.svg", "symbolic/places/only-symbolic.svg"],
    );
    theme(&root, "Parent", "[Icon Theme]\nName=Parent\n\n[32x32/mimetypes]\nSize=32\nType=Fixed\n", &["32x32/mimetypes/x-office.png", "32x32/mimetypes/text-x-generic.png"]);
    theme(&root, "hicolor", "[Icon Theme]\nName=hicolor\n\n[24x24/apps]\nSize=24\nType=Fixed\n", &["24x24/apps/last-resort.png"]);
    root
}

#[test]
fn the_chain_is_the_theme_what_it_inherits_and_hicolor_and_a_symbolic_directory_is_not_read() {
    let root = fixture("chain");
    let themes = chain(&[root.clone()], "Mine");
    assert_eq!(themes.len(), 3);
    let mine: Vec<(String, u32, bool)> = themes[0].iter().map(|d| (d.path.strip_prefix(root.join("Mine")).unwrap().display().to_string(), d.px, d.scalable)).collect();
    assert_eq!(mine, [("16x16/places".to_string(), 16, false), ("48x48/places".into(), 48, false), ("48x48@2/places".into(), 96, false), ("scalable/mimetypes".into(), 128, true)]);
    assert_eq!(resolve(&themes, "only-symbolic", 48), None);
    assert!(resolve(&themes, "last-resort", 48).unwrap().starts_with(root.join("hicolor")));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_name_takes_the_nearest_theme_then_the_best_size_then_its_shorter_names() {
    let root = fixture("pick");
    let themes = chain(&[root.clone()], "Mine");
    let rel = |name: &str, want| resolve(&themes, name, want).map(|p| p.strip_prefix(&root).unwrap().display().to_string());
    // The smallest raster that is large enough, and the largest there is when none is.
    assert_eq!(rel("folder", 48).as_deref(), Some("Mine/48x48/places/folder.png"));
    assert_eq!(rel("folder", 64).as_deref(), Some("Mine/48x48@2/places/folder.png"));
    assert_eq!(rel("folder", 256).as_deref(), Some("Mine/48x48@2/places/folder.png"));
    // The theme's own file beats its parent's, and a scalable one needs no size.
    assert_eq!(rel("text-x-generic", 48).as_deref(), Some("Mine/scalable/mimetypes/text-x-generic.svg"));
    // x-office-spreadsheet is carried by nothing, so it falls back to x-office in the parent.
    assert_eq!(rel("x-office-spreadsheet", 48).as_deref(), Some("Parent/32x32/mimetypes/x-office.png"));
    assert_eq!(rel("nothing-at-all", 48), None);
    assert_eq!(rel("../Parent/32x32/mimetypes/x-office", 48), None);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_link_keeps_its_mark_and_the_setting_off_asks_no_theme() {
    assert!(for_row(true, "folder", 0o120777, false).is_none());
    assert!(for_row(false, "folder", 0o040755, false).is_none());
}
