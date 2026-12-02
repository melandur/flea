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
