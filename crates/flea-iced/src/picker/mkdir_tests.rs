use super::RECENT_REFUSED;
use crate::picker::state::{Chooser, Effect};
use crate::picker::{request, RECENT};
use crate::wire::{Reply, Request, Row};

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
fn ctrl_n_sends_mkdir_and_the_made_folder_opens_its_field_with_the_query_gone() {
    let mut c = at("{}", vec![file("a"), file("b")]);
    c.query_typed("a");
    assert_eq!(sent(&c.new_folder()), vec![Request::Mkdir { path: "/x".into() }]);
    let e = c.op_reply(Reply::Made { path: "/x/New Folder".into() });
    assert_eq!(c.message, Some(("Created New Folder".into(), false)));
    // The same folder listed again, and a made folder is drawn whatever the query was.
    assert!(matches!(&sent(&e)[..], [Request::PickerList { path, .. }] if path == "/x"));
    assert!(!c.filtering() && !c.query.open);
    // The backend's own change for that mkdir waits for the field rather than moving its row.
    assert!(c.changed("/x").is_empty());
    c.listed(3);
    let e = c.rows_arrived(0, vec![dir("New Folder"), file("a"), file("b")]);
    assert_eq!(e, vec![Effect::FocusEdit]);
    let edit = c.making.edit.clone().unwrap();
    assert_eq!((c.cursor, edit.index, edit.source.as_str(), edit.draft.as_str()), (0, 0, "/x/New Folder", "New Folder"));
    // A refused name stays in its field with the sentence; a good one is the window's rename.
    c.edit_input("a/b".into());
    assert!(c.commit_edit().is_empty());
    assert_eq!(c.making.edit.as_ref().unwrap().error, "A name cannot be empty, . or .., or contain /.");
    c.edit_input("Invoices".into());
    assert_eq!(sent(&c.commit_edit()), vec![Request::Rename { path: "/x/New Folder".into(), to: "Invoices".into() }]);
    let e = c.op_reply(Reply::Renamed { path: "/x/Invoices".into() });
    assert!(c.making.edit.is_none());
    assert!(matches!(&sent(&e)[..], [Request::PickerList { .. }]));
    // A change that lands while that listing is in flight is owed, and paid once it has landed.
    assert!(c.changed("/x").is_empty());
    c.listed(3);
    let e = c.rows_arrived(0, vec![file("a"), file("b"), dir("Invoices")]);
    assert!(matches!(&sent(&e)[..], [Request::PickerList { .. }]));
    c.listed(3);
    assert!(c.rows_arrived(0, vec![file("a"), file("b"), dir("Invoices")]).is_empty());
    assert_eq!((c.cursor, c.making.edit.is_none()), (2, true));
}

#[test]
fn a_made_folder_past_the_held_rows_is_located_and_landed_on() {
    let mut c = at("{}", vec![]);
    c.new_folder();
    c.op_reply(Reply::Made { path: "/x/New Folder".into() });
    c.listed(500);
    let e = c.rows_arrived(0, (0..70).map(|i| dir(&format!("d{i:03}"))).collect());
    assert_eq!(sent(&e), vec![Request::Locate { path: "/x/New Folder".into() }]);
    // A window that lands before the answer asks nothing twice.
    assert!(c.rows_arrived(0, (0..70).map(|i| dir(&format!("d{i:03}"))).collect()).is_empty());
    let e = c.op_reply(Reply::Located { directory: "/x".into(), path: "/x/New Folder".into(), index: 300 });
    assert_eq!(sent(&e), vec![Request::Window { start: 283, count: 70 }]);
    let mut rows: Vec<Row> = (0..70).map(|i| dir(&format!("e{i:03}"))).collect();
    rows[17] = dir("New Folder");
    assert_eq!(c.rows_arrived(283, rows), vec![Effect::FocusEdit]);
    assert_eq!((c.cursor, c.making.edit.as_ref().unwrap().index), (300, 300));
}

#[test]
fn recent_refuses_a_new_folder_out_loud_and_sends_nothing() {
    let mut c = at("{}", vec![]);
    c.open(RECENT);
    assert!(!c.can_make());
    assert!(sent(&c.new_folder()).is_empty());
    assert_eq!(c.message, Some((RECENT_REFUSED.into(), false)));
}

#[test]
fn errors_are_said_and_escape_keeps_the_name_and_pays_the_owed_reread() {
    let mut c = at("{}", vec![file("a")]);
    // A refused mkdir is said in the footer and leaves the listing as it stands.
    c.failed_at("mkdir", "Permission denied (os error 13)", "/x");
    assert_eq!(c.message, Some(("That folder could not be created.".into(), true)));
    assert_eq!(c.rows.len(), 1);
    c.op_reply(Reply::Made { path: "/x/New Folder".into() });
    c.listed(2);
    c.rows_arrived(0, vec![dir("New Folder"), file("a")]);
    c.edit_input("a".into());
    c.commit_edit();
    // A name already taken stays in the field with the window's own sentence.
    assert!(c.failed_at("rename", "File exists (os error 17)", "/x/New Folder").is_empty());
    let edit = c.making.edit.clone().unwrap();
    assert_eq!((edit.error.as_str(), edit.pending), ("A file with that name is already here.", None));
    // Escape with no change owed costs nothing; with one owed it reads the folder again, on the name.
    c.changed("/x");
    let e = c.escape();
    assert!(c.making.edit.is_none() && !c.answered);
    assert!(matches!(&sent(&e)[..], [Request::PickerList { .. }]));
    c.listed(2);
    c.rows_arrived(0, vec![file("a"), dir("New Folder")]);
    assert_eq!(c.cursor, 1);
}

#[test]
fn a_press_on_another_row_commits_the_name_first() {
    let mut c = at("{}", vec![file("a")]);
    c.op_reply(Reply::Made { path: "/x/New Folder".into() });
    c.listed(2);
    c.rows_arrived(0, vec![dir("New Folder"), file("a")]);
    c.edit_input("Kept".into());
    assert!(c.tap_row(0).is_empty(), "a press inside the edited row is not a press elsewhere");
    assert_eq!(sent(&c.tap_row(1)), vec![Request::Rename { path: "/x/New Folder".into(), to: "Kept".into() }]);
    assert_eq!(c.cursor, 1);
    // Any listing renumbers the rows, so a chip or Ctrl+H takes the field off the row it was on.
    c.toggle_hidden();
    assert!(c.making.edit.is_none());
}
