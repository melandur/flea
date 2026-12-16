// The subtree walk behind a search request, ticked a slice at a time so a cancel is never blocked.
use crate::backend::matcher::{rank_order, Matcher};
use crate::backend::listing::Listing;
use crate::backend::mountinfo::{is_unbounded, is_virtual, mounts_below};
use std::path::PathBuf;
use std::time::Instant;

// One tick reads this many directories before the loop looks at its channel again, the same "one at a time" idea dirsize uses.
const DIRS_PER_TICK: usize = 4;

pub struct Search {
    root: PathBuf,
    // Folded once by Matcher, because the comparison runs once per entry and the query never changes mid-walk.
    matcher: Matcher,
    hidden: bool,
    // Reads root alone and never descends, which is Ctrl+F's search of the open folder.
    shallow: bool,
    // Directories still to read, each a path relative to root; the empty string is root itself.
    pending: Vec<String>,
    // Mount points below root that are matched as rows and never read, each relative to root: /proc,
    // /sys and their kind, where nothing a search looks for lives; an automount point nothing is
    // mounted on, because reading it is what mounts the share; and a mount whose server can stop
    // answering, because this walk runs on the request loop and one getdents that never returns
    // leaves the window deaf (docs/safety-review-2026-09-findings.md S18). Another local disk is
    // still walked, and root itself is never one of them: the folder a search was pointed at is
    // always read, so a share is searched by searching from inside it.
    // corner: pointed AT an indirect automount map that lists its unmounted keys, the walk still
    // opens each key and so mounts it.
    closed: Vec<String>,
    // One score per pushed match, in push order, so ranking is a permutation of the listing's spans.
    scores: Vec<i32>,
    pub scanned: usize,
    pub started: Instant,
}

impl Search {
    pub fn new(root: &str, query: &str, hidden: bool, shallow: bool) -> Search {
        // A shallow search descends nothing, so it has no mount to pass and reads no table.
        let mountinfo = if shallow { String::new() } else { std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default() };
        Search::among(root, query, hidden, shallow, &mountinfo)
    }

    // The mount table as an argument, so a test can put a mount where the box has none.
    fn among(root: &str, query: &str, hidden: bool, shallow: bool, mountinfo: &str) -> Search {
        let root = PathBuf::from(root);
        let mut closed = Vec::new();
        if !mountinfo.is_empty() {
            // The table names real paths, and a pane can be standing in a folder it reached through a link.
            let real = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
            let passed = |kind: &str| is_virtual(kind) || is_unbounded(kind);
            closed.extend(mounts_below(&real, mountinfo, passed).iter().map(|rest| rest.to_string_lossy().into_owned()));
        }
        Search {
            root,
            matcher: Matcher::new(query),
            hidden,
            shallow,
            pending: vec![String::new()],
            closed,
            scores: Vec::new(),
            scanned: 0,
            started: Instant::now(),
        }
    }

    // Returns true when the walk is finished; the caller then writes the terminal line.
    pub fn step(&mut self, listing: &mut Listing) -> bool {
        for _ in 0..DIRS_PER_TICK {
            match self.pending.pop() {
                Some(rel) => self.read_one(&rel, listing),
                None => return true,
            }
        }
        self.pending.is_empty()
    }

    fn read_one(&mut self, rel: &str, listing: &mut Listing) {
        let dir = if rel.is_empty() { self.root.clone() } else { self.root.join(rel) };
        // corner: an unreadable directory is skipped in silence, and one whose read fails part-way keeps
        // what it had: a search is a best effort over many directories, where one listing (scan.rs) fails.
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => return,
        };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // corner: a dot-prefixed name is dropped before it is counted, matching scan.rs's own hidden rule.
            if !self.hidden && name.starts_with('.') {
                continue;
            }
            self.scanned += 1;
            // d_type is free and answers is_dir with no stat, matching scan.rs's phase 1.
            let is_dir = entry.file_type().map(|f| f.is_dir()).unwrap_or(false);
            let child = if rel.is_empty() { name.to_string() } else { format!("{}/{}", rel, name) };
            // Matcher reads the name alone, or the whole relative path for a query holding a /, see
            // docs/protocol.md "search".
            if let Some(score) = self.matcher.score(&child) {
                // The row's name is its path relative to the root, so base.join(name) still reaches the file and every per-row facility works unchanged.
                listing.push(&child, is_dir);
                self.scores.push(score);
            }
            // corner: a symlink reports its own type here, so a link to a directory is never descended and no loop is possible.
            if is_dir && !self.shallow && !self.closed.contains(&child) {
                self.pending.push(child);
            }
        }
    }

    // The walk appends in discovery order, so ranking is one permutation of the spans at the end and
    // the name arena never moves. Answers whether the row order changed, because a new order
    // invalidates every outstanding row index the same way a sort does.
    pub fn rank(&self, listing: &mut Listing) -> bool {
        // A listing this walk did not fill by itself is never reordered: the scores would name other rows.
        if self.scores.len() != listing.len() || listing.len() < 2 {
            return false;
        }
        // Take the buffer out so the comparator can borrow it while spans are moved, as sort.rs does.
        let names = std::mem::take(&mut listing.names);
        let spans = &listing.spans;
        let scores = &self.scores;
        let mut order: Vec<usize> = (0..spans.len()).collect();
        order.sort_by(|&a, &b| {
            let an = &names[spans[a].off as usize..(spans[a].off + spans[a].len) as usize];
            let bn = &names[spans[b].off as usize..(spans[b].off + spans[b].len) as usize];
            rank_order(scores[a], an, scores[b], bn)
        });
        let ranked: Vec<_> = order.iter().map(|&i| spans[i]).collect();
        listing.spans = ranked;
        listing.names = names;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::testdir::TestDir;

    // Hard rule 9: every path below is inside a sandbox TestDir made and removes itself.
    fn root(d: &TestDir) -> &str {
        d.path().to_str().expect("the sandbox path is utf-8")
    }

    fn walk_all(root: &str, query: &str, hidden: bool) -> (Listing, Search) {
        let mut s = Search::new(root, query, hidden, false);
        let mut l = Listing::new();
        while !s.step(&mut l) {}
        s.rank(&mut l);
        (l, s)
    }

    // Ranked order, which is the order the client is answered in.
    fn names(l: &Listing) -> Vec<String> {
        (0..l.len()).map(|i| l.name(i).to_string()).collect()
    }

    fn sorted_names(l: &Listing) -> Vec<String> {
        let mut v = names(l);
        v.sort();
        v
    }

    #[test]
    fn matches_are_paths_relative_to_the_root() {
        let d = TestDir::new("rel");
        d.dir("tools/benches");
        d.file("tools/benches/bench-run.sh", "");
        d.file("unrelated.txt", "");

        let (l, s) = walk_all(root(&d), "bench", false);
        assert_eq!(sorted_names(&l), ["tools/benches", "tools/benches/bench-run.sh"]);
        assert_eq!(s.scanned, 4);
        // The directory match keeps its directory bit, so the client can navigate into it.
        for i in 0..l.len() {
            if l.name(i) == "tools/benches" {
                assert!(l.is_dir(i));
            }
        }
    }

    #[test]
    fn a_shallow_walk_reads_the_root_alone() {
        let d = TestDir::new("shallow");
        d.dir("bench");
        d.file("bench/bench-run.sh", "");
        d.file("bench.txt", "");

        let mut s = Search::new(root(&d), "bench", false, true);
        let mut l = Listing::new();
        // One directory to read, so the first step is also the last.
        assert!(s.step(&mut l));
        s.rank(&mut l);
        assert_eq!(names(&l), ["bench", "bench.txt"]);
        assert_eq!(s.scanned, 2);
    }

    #[test]
    fn a_query_is_plain_text_and_never_a_scattered_subsequence() {
        let d = TestDir::new("span");
        d.dir("downloads");
        d.file("downloads/helper.txt", "");
        d.file("deepbratumia_model_install_handover.md", "");

        let (scattered, _) = walk_all(root(&d), "dwnhelp", false);
        assert_eq!(names(&scattered), Vec::<String>::new());
        let (scattered, _) = walk_all(root(&d), "_dee", false);
        assert_eq!(names(&scattered), Vec::<String>::new());
        let (plain, _) = walk_all(root(&d), "_model", false);
        assert_eq!(names(&plain), ["deepbratumia_model_install_handover.md"]);
        // A / in the query reaches across the separator, so a path can still be typed.
        let (path, _) = walk_all(root(&d), "downloads/help", false);
        assert_eq!(names(&path), ["downloads/helper.txt"]);
    }

    #[test]
    fn results_arrive_ranked_rather_than_in_discovery_order() {
        let d = TestDir::new("rank");
        d.dir("bench");
        d.file("bench/unrelated-notes.txt", "");
        d.file("bench.txt", "");

        d.file("bench/my-bench.txt", "");

        let (l, _) = walk_all(root(&d), "bench", false);
        // Whatever readdir said: the whole name leads, then the name the query starts, then the one
        // where it starts a later word. A file matching only through its parent is not a result.
        assert_eq!(names(&l), ["bench", "bench.txt", "bench/my-bench.txt"]);
    }

    #[test]
    fn hidden_is_false_by_default_and_true_descends_dot_directories() {
        let d = TestDir::new("hidden");
        d.dir(".git");
        d.file(".git/bench.log", "");
        d.file("bench.txt", "");

        let (visible, vs) = walk_all(root(&d), "bench", false);
        assert_eq!(sorted_names(&visible), ["bench.txt"]);
        assert_eq!(vs.scanned, 1);

        let (all, _) = walk_all(root(&d), "bench", true);
        assert_eq!(sorted_names(&all), [".git/bench.log", "bench.txt"]);
    }

    #[test]
    fn a_symlink_to_a_parent_directory_is_never_descended() {
        let d = TestDir::new("loop");
        d.dir("sub");
        d.file("sub/bench.txt", "");
        std::os::unix::fs::symlink(d.path(), d.join("sub/up")).unwrap();

        let (l, _) = walk_all(root(&d), "bench", false);
        assert_eq!(sorted_names(&l), ["sub/bench.txt"]);
    }

    fn found(root: &std::path::Path, query: &str, mountinfo: &str) -> (Vec<String>, usize) {
        let mut s = Search::among(root.to_str().unwrap(), query, false, false, mountinfo);
        let mut l = Listing::new();
        while !s.step(&mut l) {}
        (sorted_names(&l), s.scanned)
    }

    // One table line for `at`, resolved first because the table names real paths.
    fn mount_line(id: u32, at: &std::path::Path, kind: &str) -> String {
        format!("{id} 1 0:{id} / {} rw - {kind} src rw\n", std::fs::canonicalize(at).unwrap().display())
    }

    // Six folders holding the same file. A kernel interface, an automount with nothing on it and a
    // network share are passed; an automount with a disk on it and another local disk are walked.
    #[test]
    fn a_walk_passes_what_it_must_not_open_and_reads_the_one_it_is_pointed_at() {
        let d = TestDir::new("searchmounts");
        for dir in ["docs", "proc", "auto", "share", "nas", "disk"] {
            d.dir(dir);
            d.file(&format!("{dir}/bench.txt"), "");
        }
        let table = mount_line(2, &d.join("proc"), "proc")
            + &mount_line(3, &d.join("auto"), "autofs")
            + &mount_line(4, &d.join("share"), "autofs")
            + &mount_line(5, &d.join("share"), "ext4")
            + &mount_line(6, &d.join("nas"), "nfs4")
            + &mount_line(7, &d.join("disk"), "btrfs");

        let (all, scanned_all) = found(d.path(), "bench", "");
        assert_eq!(all.len(), 6, "with no mounts there, every folder is read: {all:?}");
        let (passed, scanned) = found(d.path(), "bench", &table);
        assert_eq!(passed, ["disk/bench.txt", "docs/bench.txt", "share/bench.txt"]);
        assert_eq!(scanned, scanned_all - 3, "and what is under the three passed mounts was never read");

        assert_eq!(found(d.path(), "auto", &table).0, ["auto"], "the mount point is still a row to find");
        for pointed_at in ["auto", "proc", "nas"] {
            assert_eq!(found(&d.join(pointed_at), "bench", &table).0, ["bench.txt"], "pointed at {pointed_at}, the search reads it");
        }
    }

    #[test]
    fn a_walk_pointed_through_a_link_still_knows_the_mounts_under_it() {
        let d = TestDir::new("searchlinked");
        d.dir("real");
        d.dir("real/auto");
        d.file("real/auto/bench.txt", "");
        d.file("real/bench.txt", "");
        std::os::unix::fs::symlink(d.join("real"), d.join("link")).unwrap();
        let table = mount_line(3, &d.join("real/auto"), "autofs");
        assert_eq!(found(&d.join("link"), "bench", &table).0, ["bench.txt"]);
        assert_eq!(found(&d.join("link"), "bench", "").0, ["auto/bench.txt", "bench.txt"]);
    }

    #[test]
    fn a_missing_root_finishes_with_nothing_rather_than_failing() {
        let mut s = Search::new("/definitely/not/here", "x", false, false);
        let mut l = Listing::new();
        assert!(s.step(&mut l));
        assert_eq!(l.len(), 0);
        assert_eq!(s.scanned, 0);
    }

    #[test]
    fn a_step_reads_a_bounded_slice_so_a_cancel_is_never_blocked() {
        let d = TestDir::new("slice");
        for i in 0..DIRS_PER_TICK + 3 {
            d.dir(&format!("d{}", i));
        }
        let mut s = Search::new(root(&d), "zzz", false, false);
        let mut l = Listing::new();
        // The root read queues every child, so the first step cannot also drain them.
        assert!(!s.step(&mut l));
    }

    #[test]
    fn a_listing_the_walk_did_not_fill_is_never_reordered() {
        let s = Search::new("/definitely/not/here", "x", false, false);
        let mut l = Listing::new();
        l.push("b.txt", false);
        l.push("a.txt", false);
        assert!(!s.rank(&mut l));
        assert_eq!(names(&l), ["b.txt", "a.txt"]);
    }
}
