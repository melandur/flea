use super::*;

#[test]
fn a_copy_is_offered_as_gnomes_list_a_uri_list_and_plain_paths() {
    let out = payload(&["/t/a b".to_string(), "/t/c".to_string()], false);
    let get = |m: &str| out.iter().find(|(k, _)| k == m).map(|(_, v)| String::from_utf8(v.clone()).unwrap());
    assert_eq!(get(GNOME_MIME).as_deref(), Some("copy\nfile:///t/a%20b\nfile:///t/c"));
    assert_eq!(get(URI_MIME).as_deref(), Some("file:///t/a%20b\r\nfile:///t/c\r\n"));
    assert_eq!(get("text/plain;charset=utf-8").as_deref(), Some("/t/a b\n/t/c"));
    assert_eq!(get(KDE_CUT_MIME), None, "a copy carries no cut mark");
}

#[test]
fn a_cut_says_so_in_both_the_gnome_and_the_kde_type() {
    let out = payload(&["/t/a".to_string()], true);
    let get = |m: &str| out.iter().find(|(k, _)| k == m).map(|(_, v)| String::from_utf8(v.clone()).unwrap());
    assert_eq!(get(GNOME_MIME).as_deref(), Some("cut\nfile:///t/a"));
    assert_eq!(get(KDE_CUT_MIME).as_deref(), Some("1"));
}

#[test]
fn what_another_client_offers_reads_back_as_files_and_a_verb() {
    // Nautilus: the verb on the first line, no trailing newline; some writers end in NUL.
    assert_eq!(parse(Some("copy\nfile:///a\nfile:///b"), None, None), Some((false, vec!["file:///a".into(), "file:///b".into()])));
    assert_eq!(parse(Some("cut\nfile:///a\n\0"), Some("file:///a\r\n"), None), Some((true, vec!["file:///a".into()])));
    // Dolphin: a uri-list with KDE's mark for a cut; comments and blank lines are not files.
    assert_eq!(parse(None, Some("# from dolphin\r\nfile:///a\r\n\r\n"), Some("1")), Some((true, vec!["file:///a".into()])));
    assert_eq!(parse(None, Some("file:///a\r\n"), Some("0")), Some((false, vec!["file:///a".into()])));
    // Text, an unknown verb, or a verb with nothing under it is nothing to paste.
    assert_eq!(parse(None, None, None), None);
    assert_eq!(parse(Some("move\nfile:///a"), None, None), None);
    assert_eq!(parse(Some("copy\n"), None, None), None);
    assert_eq!(parse(None, Some("# only a comment\r\n"), None), None);
}

#[test]
fn a_copy_offered_reads_back_as_the_same_files() {
    let out = payload(&["/t/ü x".to_string()], true);
    let get = |m: &str| out.iter().find(|(k, _)| k == m).map(|(_, v)| String::from_utf8(v.clone()).unwrap());
    let (cut, uris) = parse(get(GNOME_MIME).as_deref(), get(URI_MIME).as_deref(), get(KDE_CUT_MIME).as_deref()).unwrap();
    assert!(cut);
    assert_eq!(crate::dragdrop::paths_from_uris(&uris), ["/t/ü x"]);
}

#[test]
fn text_is_offered_under_every_text_type_and_read_as_the_most_specific_one_offered() {
    let out = text_payload("a b");
    assert_eq!(out.iter().map(|(m, _)| m.as_str()).collect::<Vec<_>>(), TEXT_MIMES);
    assert!(out.iter().all(|(_, b)| b == b"a b"));
    // wl-copy offers several in its own order; the charset type wins wherever it is.
    assert_eq!(text_type(&["STRING".into(), "text/plain".into(), "text/plain;charset=utf-8".into()]), Some("text/plain;charset=utf-8"));
    assert_eq!(text_type(&["UTF8_STRING".into()]), Some("UTF8_STRING"));
    // Files alone are no text; a copy of rows carries its paths as text too.
    assert_eq!(text_type(&[GNOME_MIME.into(), URI_MIME.into()]), None);
    let rows: Vec<String> = payload(&["/t/a".to_string()], false).into_iter().map(|(m, _)| m).collect();
    assert_eq!(text_type(&rows), Some("text/plain;charset=utf-8"));
}

#[test]
fn only_a_copy_of_rows_counts_as_the_windows_files() {
    assert!(Clip(payload(&["/t/a".to_string()], false)).files());
    assert!(Clip(payload(&["/t/a".to_string()], true)).files());
    assert!(!Clip(text_payload("/t/a")).files());
}

#[test]
fn latin1_string_is_never_offered_nor_picked_for_utf8_bytes() {
    // The X11 STRING type is ISO-8859-1; the payload is UTF-8, so offering it garbles every non-ASCII name.
    assert!(text_payload("üb").iter().all(|(m, _)| m != "STRING"));
    assert!(!TEXT_MIMES.contains(&"STRING"));
    assert_eq!(text_type(&["STRING".into()]), None);
}

#[test]
fn a_dropped_text_read_keeps_valid_utf8_and_loses_only_the_bad_byte() {
    use crate::dnd::read_text;
    assert_eq!(read_text(&b"caf\xe9"[..]), "caf\u{FFFD}");
    assert_eq!(read_text("üb".as_bytes()), "üb");
    assert_eq!(read_text(&b""[..]), "");
}

// Every Cargo.lock package entry named clipboard_wayland, and whether each came from the registry.
fn clipboard_wayland_packages(lock: &str) -> Vec<bool> {
    lock.split("[[package]]").filter(|p| p.lines().any(|l| l.trim() == "name = \"clipboard_wayland\"")).map(|p| p.contains("source = ")).collect()
}

// vendor/clipboard_wayland only works while it is the copy iced's clipboard reaches. Should an iced
// upgrade want another version, Cargo builds the registry's beside the vendored one without a word,
// Flea's install() lands on a crate iced never calls, and smithay's second data device takes every
// drop again on Hyprland. One package of that name in the lock, the path one, is the patch applied.
#[test]
fn iced_reaches_the_vendored_clipboard_and_no_registry_copy() {
    assert_eq!(clipboard_wayland_packages(include_str!("../Cargo.lock")), [false], "Cargo.lock must hold vendor/clipboard_wayland alone");
    let two = "[[package]]\nname = \"clipboard_wayland\"\nversion = \"0.2.2\"\n\n[[package]]\nname = \"clipboard_wayland\"\nversion = \"0.3.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    assert_eq!(clipboard_wayland_packages(two), [false, true]);
}
