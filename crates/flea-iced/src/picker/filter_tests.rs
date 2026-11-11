use crate::picker::state::{Chooser, Effect, Listing};
use crate::picker::{request, RECENT};
use crate::wire::{PickerReply, Request, Row};

fn file(n: &str) -> Row {
    Row { n: n.into(), d: false, s: 3, m: 0, p: 0o100644, i: "text-x-generic".into(), t: false, k: 0, l: None, v: 0 }
}
fn dir(n: &str) -> Row {
    Row { d: true, i: "folder".into(), ..file(n) }
}
fn sent(e: &[Effect]) -> Vec<Request> {
    e.iter().filter_map(|e| if let Effect::Send(r) = e { Some(r.clone()) } else { None }).collect()
}
fn at(req: &str, rows: Vec<Row>) -> Chooser {
    let mut c = Chooser::new(request(req), 10);
    c.start("/x");
    c.listed(rows.len());
    c.rows_arrived(0, rows);
    c
}

#[test]
fn a_query_narrows_the_held_rows_case_insensitively_and_steps_through_what_it_shows() {
    let mut c = at("{}", vec![dir("Alpha"), file("beta"), file("gamma"), file("ALPINE.txt")]);
    c.query_typed("al");
    assert_eq!(c.query.shown, Some(vec![0, 3]));
    assert_eq!((c.view_total(), c.at_view(1), c.view_of(3), c.view_of(1)), (2, Some(3), Some(1), None));
    assert_eq!(c.query_summary(), "2 of 4 shown");
    // Down goes from row 0 to row 3, never onto the hidden rows between, and stops at the last.
    c.move_cursor(1);
    assert_eq!((c.cursor, c.cursor_view()), (3, 1));
    c.move_cursor(1);
    assert_eq!(c.cursor, 3);
    // A narrower query that hides the cursor's row puts it on the first row still standing.
    c.move_cursor(-1);
    c.query_typed("pi");
    assert_eq!((c.query.shown.clone(), c.cursor), (Some(vec![3]), 3));
    c.query_typed("x");
    assert_eq!((c.view_total(), c.query.text.as_str()), (0, "alpix"));
    for _ in 0..5 {
        c.query_backspace();
    }
    assert!(!c.filtering() && c.query.open, "an emptied line stays up and shows every row");
    assert_eq!(c.view_total(), 4);
}

#[test]
fn escape_clears_the_filter_first_and_only_a_second_one_refuses() {
    let mut c = at("{}", vec![file("a"), file("b")]);
    c.query_typed("b");
    assert!(c.escape().is_empty());
    assert!(!c.filtering() && !c.query.open && !c.answered);
    // A line opened by the chrome's button with nothing typed is still a line to take away.
    c.query_open();
    assert!(c.escape().is_empty());
    assert_eq!(c.escape(), vec![Effect::Send(Request::PickerClose), Effect::Finish(r#"{"response":1}"#.into())]);
}

#[test]
fn a_mark_stays_on_its_file_whatever_the_query_shows() {
    let mut c = at(r#"{"multiple":true}"#, vec![file("a.txt"), file("b.png"), file("c.txt")]);
    // The cursor is a listing row under a query, so Space marks the file drawn and not the index.
    c.query_typed("png");
    assert_eq!(c.cursor, 1);
    let e = c.toggle_mark(c.cursor);
    assert_eq!(sent(&e), vec![Request::PickerMark { id: 1, path: "/x/b.png".into(), directory: false, multiple: true }]);
    c.checked(PickerReply { id: 1, ok: true, marks: vec![("/x/b.png".into(), 3)], ..Default::default() });
    // Marks are paths, so a query that hides the file and one that widens again leave it marked.
    c.query_close();
    c.query_typed("txt");
    assert!(c.marked(&file("b.png")) && c.marks.len() == 1);
    c.query_close();
    assert!(c.marked(&c.rows[1].clone()) && !c.marked(&c.rows[0].clone()));
}

#[test]
fn a_chip_or_a_watched_reread_keeps_the_query_and_another_folder_forgets_it() {
    let mut c = at("{}", vec![dir("sub"), file("a"), file("sab")]);
    c.query_typed("s");
    // The same folder listed again narrows its new rows the same way, and draws none until they land.
    c.changed("/x");
    assert_eq!((c.filtering(), c.view_total(), c.query.text.as_str()), (true, 0, "s"));
    c.listed(3);
    c.rows_arrived(0, vec![dir("sub"), file("a"), file("sab")]);
    assert_eq!(c.query.shown, Some(vec![0, 2]));
    // Nothing drifts the window under a query: it narrows the rows held and nothing else.
    assert_eq!(c.drifted(0), None);
    // Walking into a folder, or opening Recent, forgets it.
    c.enter(0);
    assert!(!c.filtering() && c.query.text.is_empty());
    c.query_typed("q");
    c.open(RECENT);
    assert!(c.query.text.is_empty() && !c.query.open);
    assert_eq!(c.state, Listing::Loading);
}

#[test]
fn a_recent_row_is_matched_by_the_leaf_it_draws() {
    let mut c = at("{}", vec![]);
    c.open(RECENT);
    c.recent_read(vec!["/home/u/photo.png".into()]);
    c.listed(2);
    c.rows_arrived(0, vec![file("home/u/photo.png"), file("home/notes.txt")]);
    c.query_typed("home");
    assert_eq!(c.view_total(), 0, "the folders above a recent file are not its name");
    c.query_close();
    c.query_typed("PHO");
    assert_eq!(c.query.shown, Some(vec![0]));
}
