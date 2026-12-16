use crate::backend::listing::Listing;
use crate::error::{from_io, FleaError};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::time::Instant;

// Phase 1 never stats: d_type is free, see AGENTS.md "Two-phase listing".
// hidden:false is the shell's own dotfile convention, matched here rather than left to the client.
pub fn scan(path: &str, hidden: bool) -> Result<(Listing, f64), FleaError> {
    let t = Instant::now();
    let rd = match fs::read_dir(path) {
        Ok(rd) => rd,
        Err(e) => return Err(from_io("scan", path, &e)),
    };
    let mut l = Listing::new();
    let kind = |e: &fs::DirEntry| e.file_type().ok().map(|kind| (kind.is_dir(), kind.is_symlink()));
    fill(&mut l, hidden, rd, |e| e.file_name(), kind).map_err(|e| from_io("scan", path, &e))?;
    Ok((l, t.elapsed().as_secs_f64() * 1000.0))
}

// The loop apart from where its entries come from, so a test can hand it a read that fails.
// A read error part-way through fails the listing. std ends the stream at the first one, so skipping
// it drew a folder cut short there as if it were whole, which on a flaky mount is files gone unsaid.
// corner: a typeless entry becomes a file, see AGENTS.md.
// corner: a non-UTF8 name goes lossy here and then cannot be stat'd, see AGENTS.md.
fn fill<E>(
    l: &mut Listing,
    hidden: bool,
    entries: impl Iterator<Item = std::io::Result<E>>,
    name: impl Fn(&E) -> std::ffi::OsString,
    kind: impl Fn(&E) -> Option<(bool, bool)>,
) -> std::io::Result<()> {
    for entry in entries {
        let entry = entry?;
        let name = name(&entry);
        let name = name.to_string_lossy();
        // corner: a dot-prefixed name is dropped before any stat, so a hidden directory costs nothing when hidden is false.
        if !hidden && name.starts_with('.') {
            continue;
        }
        let (is_dir, is_symlink) = kind(&entry).unwrap_or((false, false));
        let index = l.len();
        l.push(&name, is_dir);
        l.spans[index].is_symlink = is_symlink;
    }
    Ok(())
}

// The st_mode of a path whose listing failed. The stat outlives the denial: /root answers mode
// 0o40750 to anyone while opendir on it is refused, which is what lets a denied pane draw the
// directory's own permission string instead of nothing. Zero when the stat failed too, and a real
// st_mode always carries its file-type bits, so zero can only mean "I could not look".
pub fn mode_of(path: &str) -> u32 {
    match fs::metadata(path) {
        Ok(m) => m.mode(),
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::testdir::TestDir;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn reads_files_and_marks_directories() {
        let d = TestDir::new("scan-basic");
        d.file("a.txt", "");
        d.dir("sub");

        let (l, _) = scan(d.path().to_str().unwrap(), false).unwrap();
        assert_eq!(l.len(), 2);

        let mut seen_file = false;
        let mut seen_dir = false;
        for i in 0..l.len() {
            if l.name(i) == "a.txt" && !l.is_dir(i) {
                seen_file = true;
            }
            if l.name(i) == "sub" && l.is_dir(i) {
                seen_dir = true;
            }
        }
        assert!(seen_file, "expected a.txt as a file");
        assert!(seen_dir, "expected sub as a directory");
    }

    #[test]
    fn an_empty_directory_yields_an_empty_listing() {
        let d = TestDir::new("scan-empty");
        let empty = d.dir("empty");
        let (l, _) = scan(empty.to_str().unwrap(), false).unwrap();
        assert_eq!(l.len(), 0);
    }

    #[test]
    fn a_missing_directory_is_an_error_naming_the_path() {
        let d = TestDir::new("scan-missing");
        let missing = d.join("missing");
        let path = missing.to_str().unwrap();
        let e = scan(path, false).unwrap_err();
        assert_eq!(e.where_, "scan");
        assert_eq!(e.path, path);
        assert!(!e.msg.is_empty());
    }

    // The read that fails after two good entries is what a flaky mount hands back: EIO part-way, and
    // then std ends the stream. The listing must fail, and not come back holding the two it had.
    #[test]
    fn a_read_that_fails_part_way_fails_the_listing_instead_of_cutting_it_short() {
        let eio = || std::io::Error::from_raw_os_error(5);
        let name = |e: &(&str, bool)| std::ffi::OsString::from(e.0);
        let kind = |e: &(&str, bool)| Some((e.1, false));
        let mut l = Listing::new();
        let broken = vec![Ok(("a.txt", false)), Ok(("sub", true)), Err(eio())];
        let e = fill(&mut l, false, broken.into_iter(), name, kind).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(5), "the read's own error is what comes back");

        // The same entries with no error fill the listing, so the failure above is the error's doing.
        let mut l = Listing::new();
        let whole: Vec<std::io::Result<(&str, bool)>> = vec![Ok(("a.txt", false)), Ok(("sub", true)), Ok((".hidden", false))];
        fill(&mut l, false, whole.into_iter(), name, kind).unwrap();
        assert_eq!((l.len(), l.name(0), l.is_dir(0), l.name(1), l.is_dir(1)), (2, "a.txt", false, "sub", true));
    }

    #[test]
    fn a_directory_that_cannot_be_listed_still_answers_its_own_mode() {
        let d = TestDir::new("scan-mode");
        let locked = d.dir("locked");
        // Write and enter, never read: opendir is refused while stat still answers.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o300)).unwrap();

        let listed = scan(locked.to_str().unwrap(), false);
        let mode = mode_of(locked.to_str().unwrap());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(listed.is_err(), "a directory with no read bit cannot be listed");
        assert_eq!(mode & 0o777, 0o300, "the stat answered the permission bits, got {:o}", mode);
        assert_eq!(mode & 0o170000, 0o040000, "and the file-type bits say directory, got {:o}", mode);
    }

    #[test]
    fn a_path_that_cannot_be_stat_at_all_answers_zero() {
        let d = TestDir::new("scan-missing-mode");
        assert_eq!(mode_of(d.join("missing").to_str().unwrap()), 0);
    }

    #[test]
    fn a_dotfile_is_skipped_by_default_and_listed_when_hidden_is_true() {
        let d = TestDir::new("scan-hidden");
        let listing = d.dir("listing");
        d.file("listing/.dotfile", "");
        d.dir("listing/.dotdir");
        d.file("listing/plain.txt", "");

        let (visible, _) = scan(listing.to_str().unwrap(), false).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible.name(0), "plain.txt");

        let (all, _) = scan(listing.to_str().unwrap(), true).unwrap();
        assert_eq!(all.len(), 3);
        let mut names: Vec<&str> = (0..all.len()).map(|i| all.name(i)).collect();
        names.sort();
        assert_eq!(names, [".dotdir", ".dotfile", "plain.txt"]);
    }
}
