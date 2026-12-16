use crate::backend::mountinfo::{is_unbounded, mount_type_in, mounts_below, AUTOFS};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

// A directory over this deadline answers with what it saw, marked partial: a floor, not a wrong exact
// number. 250 ms rather than the 2000 ms this carried until 2026-09-18: the walk is one row of a
// listing, a queue of fourteen rows at two seconds each is a twenty-eight second worst case for one
// folder, and ui/Row.qml already draws the partial marker, so ">318 GB" now beats an exact number
// later. Measured on this box: /home/melandur drained in 2679 ms against the old ceiling.
const DEADLINE_MS: u64 = 250;

// What the mount a walk's root sits on means for the walk.
#[derive(Debug, PartialEq)]
enum Root {
    // An ordinary tree, walked under the deadline.
    Walked,
    // A mount whose server can stop answering: its own entry and a count of its children, nothing below.
    Refused,
    // An automount point with nothing mounted on it, or a name under one. Not opened and not stat-ed,
    // because either is what mounts the share: a Size column is not a request to mount anything.
    Automount,
}

// Split from the walk so a test names the type without needing such a mount on the box.
fn root_of(real: &Path, mountinfo: &str) -> Root {
    match mount_type_in(real, mountinfo).as_deref() {
        Some(AUTOFS) => Root::Automount,
        Some(kind) if is_unbounded(kind) => Root::Refused,
        _ => Root::Walked,
    }
}

pub struct DirSize {
    pub bytes: u64,
    pub partial: bool,
    // The directory's OWN children, counted without descending: what a file manager's Items column
    // means, and what `ls -A | wc -l` answers. None is a directory whose entries could not be read
    // at all, which the column draws as nothing rather than as a zero it did not measure. Counted
    // by its own read_dir rather than inside the recursion below, so a walk the deadline stopped
    // still answers an exact count beside its partial total.
    pub entries: Option<u64>,
}

// Hidden children included: the count is of what the directory holds, not of what a listing with
// the operator's current Show hidden files setting happens to draw.
fn children(path: &Path) -> Option<u64> {
    Some(std::fs::read_dir(path).ok()?.filter_map(Result::ok).count() as u64)
}

// walk_until is the testable core: a test passes an already-past deadline to force partial without waiting.
pub fn walk(path: &Path) -> DirSize {
    walk_cancellable(path, &AtomicBool::new(false))
}

// What the walker thread runs: the clock bounds a slow tree, the flag ends one the client has left.
// A refused mount answers before either, with its own directory entry and nothing under it.
pub fn walk_cancellable(path: &Path, stop: &AtomicBool) -> DirSize {
    walk_dated(path, stop).0
}

// The same walk with the directory's own mtime as it stood before anything was measured, which is
// what a remembered size is later checked against. None wherever the answer is a floor, since a
// floor is never remembered: so an automount point is not stat-ed for it either.
pub fn walk_dated(path: &Path, stop: &AtomicBool) -> (DirSize, Option<SystemTime>) {
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    walk_in(path, stop, &mountinfo)
}

// The mount table as an argument, so a test can put a mount where the box has none.
fn walk_in(path: &Path, stop: &AtomicBool, mountinfo: &str) -> (DirSize, Option<SystemTime>) {
    // The table names real paths and a row can be reached through a link. Resolving a name is a run
    // of readlinks, which mounts nothing.
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match root_of(&real, mountinfo) {
        Root::Automount => return (DirSize { bytes: 0, partial: true, entries: None }, None),
        Root::Refused => {
            let bytes = path.symlink_metadata().map(|m| m.size()).unwrap_or(0);
            // A refused mount is not descended into, and its own children are still countable.
            return (DirSize { bytes, partial: true, entries: children(path) }, None);
        }
        Root::Walked => {}
    }
    let mtime = path.symlink_metadata().and_then(|m| m.modified()).ok();
    let deadline = Instant::now() + Duration::from_millis(DEADLINE_MS);
    // A size is of one filesystem, as `du -x` counts it: every mount point below the root is passed,
    // whatever is mounted there, and the total is then a floor. That is what keeps a walk of /home
    // out of /home/<user>/TresoritDrive, which the root's own verdict never asks about, and out of
    // an automount point it would mount by entering. Collected once, named the way the walk will
    // meet them, and compared on the way down.
    let skip: Vec<PathBuf> = mounts_below(&real, mountinfo, |_| true).iter().map(|rest| path.join(rest)).collect();
    (walk_guarded(path, &|| stop.load(Ordering::Relaxed) || Instant::now() >= deadline, &skip), mtime)
}

// walk_while with a set of directories it will not descend into, each one marking the total partial.
pub fn walk_guarded(path: &Path, stop: &dyn Fn() -> bool, skip: &[PathBuf]) -> DirSize {
    let mut bytes = 0u64;
    let mut partial = false;
    match path.symlink_metadata() {
        Ok(meta) => bytes += meta.size(),
        Err(_) => partial = true,
    }
    walk_into(path, stop, skip, &mut bytes, &mut partial);
    DirSize { bytes, partial, entries: children(path) }
}

pub fn walk_until(path: &Path, deadline: Instant) -> DirSize {
    walk_while(path, &|| Instant::now() >= deadline)
}

// Issue F1e: a copy's walk answers to the copy and not to a clock. The listing needs a floor inside
// two seconds; the transfer needs the whole total, however long the tree takes, or it draws no
// estimate at all, so the stop it is given is its own cancel rather than a deadline.
pub fn walk_while(path: &Path, stop: &dyn Fn() -> bool) -> DirSize {
    walk_guarded(path, stop, &[])
}

// Recursion, not an explicit stack: a tree deep enough to blow it is not a shape this one box produces.
fn walk_into(path: &Path, stop: &dyn Fn() -> bool, skip: &[PathBuf], bytes: &mut u64, partial: &mut bool) {
    if stop() {
        *partial = true;
        return;
    }
    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        // Permission denied or vanished mid-walk: what was already counted stays, marked partial.
        Err(_) => {
            *partial = true;
            return;
        }
    };
    for entry in entries {
        if stop() {
            *partial = true;
            return;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                *partial = true;
                continue;
            }
        };
        // d_type is free and answers is_symlink/is_dir with no stat, matching scan.rs's own phase 1.
        let file_type = match entry.file_type() {
            Ok(t) => t,
            Err(_) => {
                *partial = true;
                continue;
            }
        };
        if file_type.is_symlink() {
            // Not followed, matching du's default; DirEntry::metadata is lstat, so only the link's own small size counts.
            if let Ok(meta) = entry.metadata() {
                *bytes += meta.size();
            } else {
                *partial = true;
            }
            continue;
        }
        let child = file_type.is_dir().then(|| entry.path());
        // A mount point is passed before it is stat-ed: std's stat is statx without AT_NO_AUTOMOUNT,
        // which mounts an idle automount, and a dead server can hang the stat of its own root.
        if child.as_ref().is_some_and(|dir| skip.contains(dir)) {
            *partial = true;
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                *partial = true;
                continue;
            }
        };
        *bytes += meta.size();
        if let Some(dir) = child {
            walk_into(&dir, stop, skip, bytes, partial);
        }
    }
}

#[cfg(test)]
#[path = "dirsize_tests.rs"]
mod tests;
