use super::*;
use crate::backend::testdir::TestDir;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::fs::PermissionsExt;

fn fixture(tag: &str) -> (TestDir, std::path::PathBuf) {
    let sandbox = TestDir::new(tag);
    let tree = sandbox.dir("tree");
    (sandbox, tree)
}

#[test]
fn an_empty_directory_counts_only_its_own_entry() {
    let (_sandbox, d) = fixture("dirsize-empty");
    let result = walk(&d);
    let own = fs::symlink_metadata(&d).unwrap().size();
    assert_eq!(result.bytes, own);
    assert!(!result.partial);
}

#[test]
fn files_and_nested_directories_sum_together() {
    let (_sandbox, d) = fixture("dirsize-nested");
    fs::write(d.join("a.txt"), "abc").unwrap();
    fs::create_dir(d.join("sub")).unwrap();
    fs::write(d.join("sub/b.txt"), "de").unwrap();
    let result = walk(&d);
    let expected = fs::symlink_metadata(&d).unwrap().size()
        + fs::symlink_metadata(d.join("a.txt")).unwrap().size()
        + fs::symlink_metadata(d.join("sub")).unwrap().size()
        + fs::symlink_metadata(d.join("sub/b.txt")).unwrap().size();
    assert_eq!(result.bytes, expected);
    assert!(!result.partial);
}

#[test]
fn a_symlink_is_not_followed() {
    // The target lives outside the walked tree, so a followed link is the only way its 100,000 bytes could ever show up.
    let (_sandbox, d) = fixture("dirsize-symlink");
    let (_target_sandbox, target) = fixture("dirsize-symlink-target");
    fs::write(target.join("huge.bin"), vec![0u8; 100_000]).unwrap();
    symlink(&target, d.join("link")).unwrap();
    let result = walk(&d);
    let expected = fs::symlink_metadata(&d).unwrap().size()
        + fs::symlink_metadata(d.join("link")).unwrap().size();
    assert_eq!(result.bytes, expected);
    assert!(result.bytes < 100_000, "the symlink's own small size counts, not the target it points at");
}

#[test]
fn an_expired_deadline_marks_partial_and_keeps_what_it_saw() {
    let (_sandbox, d) = fixture("dirsize-deadline");
    fs::write(d.join("a.txt"), "abc").unwrap();
    let past = Instant::now() - Duration::from_secs(1);
    let result = walk_until(&d, past);
    assert!(result.partial);
}

// Directive 50: a copy's walk carries no deadline, so what ends it early is its own stop, which
// the transfer sets on a cancel and on its own completion.
#[test]
fn a_walk_ends_on_its_stop_rather_than_on_a_clock() {
    let (_sandbox, d) = fixture("dirsize-stop");
    // Flat, so the stop fires between two entries rather than on the way into another directory.
    for name in ["a", "b", "c", "d", "e", "f"] {
        fs::write(d.join(name), "abcdefgh").unwrap();
    }
    fs::create_dir(d.join("inner")).unwrap();
    fs::write(d.join("inner/g"), "abcdefgh").unwrap();
    let whole = walk_while(&d, &|| false);
    assert!(!whole.partial, "a stop that never fires walks the tree whole");
    // Fires part way in, so the stop inside the loop is what ends it rather than the one on entry.
    let seen = std::sync::atomic::AtomicUsize::new(0);
    let cut = walk_while(&d, &|| seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3);
    assert!(cut.partial, "a stop that fires leaves a floor, which publishes no total at all");
    // The root's own entry is counted before the walk starts, so an entry seen is bytes above that.
    let root_only = fs::symlink_metadata(&d).unwrap().size();
    assert!(cut.bytes > root_only, "and it keeps what it saw before the stop: {} against {}", cut.bytes, root_only);
    assert!(cut.bytes < whole.bytes, "which is less than the whole tree: {} against {}", cut.bytes, whole.bytes);
    // The other entry point on the same tree, whose clock still bounds it where the copy's has none.
    let past = Instant::now() - Duration::from_secs(1);
    assert!(walk_until(&d, past).partial, "the listing's own deadline still bounds it");
}

#[test]
fn a_permission_denied_subtree_adds_what_it_saw_and_marks_partial() {
    let (_sandbox, d) = fixture("dirsize-denied");
    fs::write(d.join("visible.txt"), "abc").unwrap();
    fs::create_dir(d.join("locked")).unwrap();
    fs::write(d.join("locked/hidden.txt"), "xyz").unwrap();
    fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let result = walk(&d);
    fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.partial, "a subtree it could not read must mark partial");
    let expected_min = fs::symlink_metadata(&d).unwrap().size()
        + fs::symlink_metadata(d.join("visible.txt")).unwrap().size();
    assert!(result.bytes >= expected_min, "what the walk could see must still be counted");
}

// The mount that started this: a walk of fuse.tresoritfs burned the whole ceiling every visit,
// and the ceiling is only checked between entries, so a hung daemon is not bounded by it at all.
#[test]
fn an_unbounded_mount_is_refused_rather_than_walked() {
    let info = "1 0 8:1 / / rw - btrfs /dev/a rw\n\
                2 1 0:9 / /home/gm/TresoritDrive rw - fuse.tresoritfs tresoritfs rw\n\
                3 1 0:10 / /mnt/share rw - nfs4 server:/x rw\n\
                4 1 0:11 / /mnt/idle rw - autofs systemd-1 rw,direct\n";
    assert_eq!(root_of(Path::new("/home/gm/TresoritDrive/deep/file"), info), Root::Refused);
    assert_eq!(root_of(Path::new("/mnt/share"), info), Root::Refused);
    assert_eq!(root_of(Path::new("/mnt/idle"), info), Root::Automount);
    assert_eq!(root_of(Path::new("/home/gm/code"), info), Root::Walked, "a local tree is still walked");
    assert_eq!(root_of(Path::new("/home/gm"), ""), Root::Walked, "an unreadable mountinfo refuses nothing");
}

// One mount table line for `at`, which is resolved first because the table names real paths.
fn mount_line(id: u32, at: &Path, kind: &str) -> String {
    format!("{id} 1 0:{id} / {} rw - {kind} src rw\n", fs::canonicalize(at).unwrap().display())
}

// The walk the walker thread runs, against a mount table the test wrote.
fn sized(path: &Path, mountinfo: &str) -> DirSize {
    walk_in(path, &AtomicBool::new(false), mountinfo).0
}

// The root's own verdict covers the root alone. Listing /home and asking for the size of the user's
// own directory is not refused -- that mount is local -- and walked straight into the cloud mount
// inside it, which is the case the first shape of this missed entirely. The exact floor is the
// point: the mount's own entry is not counted, because the stat that would count it is the call a
// dead server hangs and an idle automount answers by mounting.
#[test]
fn a_mount_below_the_root_is_passed_without_being_entered_or_counted() {
    let (_sandbox, d) = fixture("dirsize-nested-mount");
    let inner = d.join("cloud");
    fs::create_dir(&inner).unwrap();
    fs::write(inner.join("big.bin"), vec![0u8; 80_000]).unwrap();
    fs::write(d.join("kept.txt"), "abc").unwrap();
    let own = fs::symlink_metadata(&d).unwrap().size() + fs::symlink_metadata(d.join("kept.txt")).unwrap().size();
    let whole = sized(&d, "");
    assert!(!whole.partial && whole.bytes > own + 80_000, "no mount there, so the tree is walked whole");
    // A size is of one filesystem: another local disk is a boundary like a share or an automount.
    for kind in ["fuse.rclone", "nfs4", "autofs", "ext4", "proc"] {
        let passed = sized(&d, &mount_line(9, &inner, kind));
        assert!(passed.partial, "passing a {kind} mount makes the total a floor");
        assert_eq!(passed.bytes, own, "and neither it nor anything under it is counted");
        assert_eq!(passed.entries, Some(2), "while the walked folder's own children still are");
    }
    let elsewhere = sized(&d, &mount_line(9, &d.join("kept.txt"), "ext4"));
    assert!(!elsewhere.partial && elsewhere.bytes == whole.bytes, "a mount that is not a folder of this walk stops nothing");
    let guarded = walk_guarded(&d, &|| false, &[inner]);
    assert!(guarded.partial && guarded.bytes == own, "the list a walk is handed is what decides");
}

// The mount points themselves, which is what the walk carries down rather than re-reading
// /proc/self/mountinfo for every directory it enters.
#[test]
fn the_mount_points_below_a_walk_are_collected_with_their_paths_decoded() {
    let info = "1 0 8:1 / / rw - btrfs /dev/a rw\n\
                2 1 0:9 / /home/gm/My\\040Cloud rw - fuse.rclone remote: rw\n\
                3 1 0:10 / /home/gm/code rw - btrfs /dev/a rw\n\
                4 1 0:11 / /mnt/nas rw - nfs4 server:/x rw\n\
                5 1 0:12 / /home/gm/share rw - autofs systemd-1 rw,direct\n";
    let mut mounts = mounts_below(Path::new("/home/gm"), info, |_| true);
    mounts.sort();
    assert_eq!(mounts, ["My Cloud", "code", "share"].map(PathBuf::from), "the three under this walk, as it will meet them");
    assert_eq!(mounts_below(Path::new("/"), info, |_| true).len(), 4, "and the root is never below itself");
}

// A local FUSE filesystem is bounded and must still be measured: the prefix rule this replaced
// refused mergerfs, gocryptfs, bindfs and squashfuse along with the cloud mounts.
#[test]
fn a_local_fuse_filesystem_is_still_walked() {
    let local = "1 0 0:9 / /srv/pool rw - fuse.mergerfs pool rw\n";
    assert_eq!(root_of(Path::new("/srv/pool/films"), local), Root::Walked);
    let cloud = "1 0 0:9 / /srv/pool rw - fuse.rclone remote: rw\n";
    assert_eq!(root_of(Path::new("/srv/pool/films"), cloud), Root::Refused);
    let (_sandbox, d) = fixture("dirsize-localfuse");
    fs::write(d.join("a.bin"), vec![0u8; 9_000]).unwrap();
    let walked = sized(&d, &mount_line(9, &d, "fuse.mergerfs"));
    assert!(!walked.partial && walked.bytes > 9_000, "a row that is such a mount is measured whole");
}

// An automount point with nothing on it answers without being opened or stat-ed, so it has no
// size, no count and no mtime; with a disk mounted on it, the row is an ordinary folder again.
#[test]
fn an_idle_automount_is_never_opened_and_a_mounted_one_is_walked() {
    let (_sandbox, d) = fixture("dirsize-automount");
    let auto = d.join("auto");
    fs::create_dir(&auto).unwrap();
    fs::write(auto.join("big.bin"), vec![0u8; 80_000]).unwrap();
    fs::write(auto.join("small.txt"), "abc").unwrap();
    let still = AtomicBool::new(false);
    let idle = mount_line(50, &auto, "autofs");

    let (asked, mtime) = walk_in(&auto, &still, &idle);
    assert!(asked.partial && asked.bytes == 0);
    assert_eq!(asked.entries, None, "its children were not read, because the read is what mounts it");
    assert!(mtime.is_none(), "and it was not stat-ed for an mtime, because the stat mounts it too");

    let (plain, mtime) = walk_in(&auto, &still, "");
    assert_eq!(plain.entries, Some(2), "the same folder with no mount there counts both");
    assert_eq!(mtime, fs::symlink_metadata(&auto).unwrap().modified().ok(), "and carries the mtime a remembered size is checked against");

    let (under, mtime) = walk_in(&auto, &still, &(idle + &mount_line(51, &auto, "ext4")));
    assert!(!under.partial && under.entries == Some(2) && under.bytes > 80_000, "a disk mounted on it is an ordinary folder");
    assert!(mtime.is_some());
}

// The table names real paths, and a pane can be standing in a folder it reached through a link.
#[test]
fn a_walk_that_reached_its_root_through_a_link_still_knows_the_mounts() {
    let (_sandbox, d) = fixture("dirsize-linked");
    let auto = d.join("real/auto");
    fs::create_dir_all(&auto).unwrap();
    fs::write(auto.join("big.bin"), vec![0u8; 80_000]).unwrap();
    symlink(d.join("real"), d.join("link")).unwrap();
    let idle = mount_line(50, &auto, "autofs");

    let through = sized(&d.join("link"), &idle);
    let direct = sized(&d.join("real"), &idle);
    assert!(direct.partial && direct.bytes < 80_000, "the direct walk passes the automount: {}", direct.bytes);
    assert!(through.partial && through.bytes < 80_000, "and so does the one through the link: {}", through.bytes);
    let onto = sized(&d.join("link/auto"), &idle);
    assert!(onto.partial && onto.entries.is_none(), "a row that is the automount, named through the link, is not opened");
    let share = sized(&d.join("link/auto"), &mount_line(50, &auto, "nfs4"));
    assert!(share.partial && share.entries == Some(1), "and a share named through the link is refused, not walked");
}

// A refused mount still answers, because the Size cell needs a floor and a marker, not silence.
// Its children are still countable, which is the whole reason the count is its own read_dir rather
// than a number the recursion accumulates.
#[test]
fn a_refused_mount_answers_its_own_entry_and_partial() {
    let (_sandbox, d) = fixture("dirsize-refused");
    fs::write(d.join("a.txt"), "abc").unwrap();
    fs::create_dir(d.join("sub")).unwrap();
    fs::write(d.join("sub/big.bin"), vec![0u8; 80_000]).unwrap();
    let answered = sized(&d, &mount_line(9, &d, "fuse.tresoritfs"));
    assert_eq!(answered.bytes, fs::symlink_metadata(&d).unwrap().size(), "its own entry and nothing under it");
    assert!(answered.partial);
    assert_eq!(answered.entries, Some(2));
}

// Issue: only the scroll handlers cancelled a walk, so a navigation waited for one it would discard.
#[test]
fn a_raised_flag_ends_the_walk_where_the_clock_would_not() {
    let (_sandbox, d) = fixture("dirsize-flag");
    for name in ["a", "b", "c", "d", "e", "f"] {
        fs::write(d.join(name), "abcdefgh").unwrap();
    }
    let stop = AtomicBool::new(true);
    let cut = walk_cancellable(&d, &stop);
    assert!(cut.partial, "a flag raised before the walk leaves a floor, not a total");
    let whole = walk_cancellable(&d, &AtomicBool::new(false));
    assert!(!whole.partial, "and a flag that stays down walks the tree whole");
    assert!(cut.bytes < whole.bytes, "{} against {}", cut.bytes, whole.bytes);
}

// The ceiling is a listing's patience, not a measurement's: fourteen rows at the old two seconds
// was a twenty-eight second worst case for one folder.
#[test]
fn the_deadline_is_a_quarter_second() {
    assert_eq!(DEADLINE_MS, 250);
}

#[test]
fn a_missing_directory_answers_zero_and_partial_rather_than_a_panic() {
    let result = walk(Path::new("/definitely/not/here/flea-dirsize-test"));
    assert_eq!(result.bytes, 0);
    assert!(result.partial);
}
