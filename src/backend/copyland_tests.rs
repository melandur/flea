// A copy that wrote every byte and still has no file: copyfile.rs `land`, driven through the copy.
use super::*;
use crate::backend::landed;
use crate::backend::testdir::TestDir;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn quiet<'a>(flag: &'a AtomicBool, sink: &'a mut dyn FnMut(u64, u64)) -> Progress<'a> {
    Progress { cancel: flag, on_bytes: sink, partial: None, tree: None }
}

// The three ways a copy can have written every byte and still not have a file: close refuses, the
// destination never shows all of it, or it shows it late. Each is driven through the copy itself.
#[test]
fn a_copy_whose_close_fails_is_a_failed_copy_that_names_what_it_left() {
    let d = TestDir::new("copyclosefails");
    let src = d.file("src.bin", "0123456789");
    let dst = d.join("dst.bin");
    let flag = AtomicBool::new(false);
    let mut sink = |_: u64, _: u64| {};
    let mut p = quiet(&flag, &mut sink);
    landed::test_fail_closes(Some(5));
    let r = copy_any(&src, &dst, &mut p);
    landed::test_fail_closes(None);
    let e = r.expect_err("close answered EIO, so the bytes cannot be trusted");
    assert_eq!((e.where_.as_str(), e.path.as_str()), ("copy", dst.to_str().unwrap()));
    assert!(e.msg.to_lowercase().contains("input/output"), "close's own error is what is said: {}", e.msg);
    assert_eq!(p.partial.as_deref(), Some(dst.as_path()), "what was left is named for the journal");
    assert!(dst.exists(), "and it stays, because removing on a transient error would destroy data");
}

#[test]
fn a_copy_the_destination_never_shows_whole_fails_and_one_that_lands_late_does_not() {
    let d = TestDir::new("copylanding");
    let src = d.file("src.bin", "0123456789");
    let flag = AtomicBool::new(false);
    let mut sink = |_: u64, _: u64| {};

    let never = d.join("never.bin");
    let mut p = quiet(&flag, &mut sink);
    landed::test_short_looks(usize::MAX, Some(Duration::from_millis(120)));
    let r = copy_any(&src, &never, &mut p);
    landed::test_short_looks(0, None);
    let e = r.expect_err("the destination never showed ten bytes");
    assert_eq!(e.msg, landed::FILE_UNCONFIRMED);
    assert_eq!(p.partial.as_deref(), Some(never.as_path()));

    // Two short looks and then the whole file, the way an upload that outlives its close arrives.
    let late = d.join("late.bin");
    let mut p = quiet(&flag, &mut sink);
    landed::test_short_looks(2, None);
    let r = copy_any(&src, &late, &mut p);
    landed::test_short_looks(0, None);
    r.expect("a landing that arrives is waited for");
    assert!(p.partial.is_none());
    assert_eq!(std::fs::read_to_string(&late).unwrap(), "0123456789");
}

// A cancel that arrives while the landing is waited for goes the way a cancel between chunks does:
// the destination is removed and no partial is reported.
#[test]
fn a_cancel_while_a_landing_is_waited_for_removes_the_destination() {
    let d = TestDir::new("copylandcancel");
    let src = d.file("src.bin", "0123456789");
    let dst = d.join("dst.bin");
    let flag = AtomicBool::new(false);
    let mut sink = |_: u64, _: u64| {};
    let mut p = quiet(&flag, &mut sink);
    landed::test_short_looks(usize::MAX, Some(Duration::from_secs(20)));
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        copy_any(&src, &dst, &mut p)
    });
    landed::test_short_looks(0, None);
    assert_eq!(r.expect_err("the wait was cancelled").msg, "cancelled");
    assert!(!dst.exists(), "a cancelled copy leaves nothing behind");
    assert!(p.partial.is_none(), "and a cancel never reports a partial");
}

// A tree reaches its files through the held directory's own /proc entry, so the fresh look has to
// work by that path too: this is the whole check running on a nested copy with nothing faked.
#[test]
fn a_tree_copy_lands_every_file_through_the_held_directory() {
    let d = TestDir::new("copylandtree");
    let src = d.dir("src");
    std::fs::create_dir(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbbb").unwrap();
    std::fs::write(src.join("sub/empty"), "").unwrap();
    let flag = AtomicBool::new(false);
    let mut sink = |_: u64, _: u64| {};
    let mut p = quiet(&flag, &mut sink);
    copy_any(&src, &d.join("dst"), &mut p).expect("a tree of ordinary files lands");
    assert!(p.partial.is_none());
    assert_eq!(std::fs::read_to_string(d.join("dst/sub/b.txt")).unwrap(), "bbbbb");
    assert_eq!(std::fs::metadata(d.join("dst/sub/empty")).unwrap().len(), 0);
}
