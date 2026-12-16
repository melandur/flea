// A written file counts only once its close has answered and a fresh look by name shows all of it.
use crate::error::FleaError;
use std::os::unix::io::IntoRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// What a copy says of a file its destination never showed whole.
pub const FILE_UNCONFIRMED: &str = "copied, but the drive did not confirm the file";
// gvfs answers close before a WebDAV or phone upload has ended, so a short landing is looked at again this often.
const RECHECK: Duration = Duration::from_millis(50);
// Every landing gets this long whatever its size, plus one second a MiB, the slowest upload waited for.
const LANDING_FLOOR: Duration = Duration::from_secs(10);
const SLOWEST_BYTES_PER_SECOND: u64 = 1024 * 1024;

extern "C" {
    fn close(fd: std::ffi::c_int) -> std::ffi::c_int;
}

// Why a written file does not count.
#[derive(Debug)]
pub enum Unlanded {
    // close(2) or the fresh look failed, with the error as given.
    Failed(std::io::Error),
    // The name holds something other than a regular file, or another number of bytes than were written.
    Short,
    Cancelled,
}

impl Unlanded {
    pub fn error(self, op: &str, path: &Path) -> FleaError {
        let path = path.to_string_lossy();
        let msg = match self {
            Unlanded::Failed(e) => return crate::error::from_io(op, &path, &e),
            Unlanded::Short => FILE_UNCONFIRMED,
            Unlanded::Cancelled => "cancelled",
        };
        FleaError { where_: op.to_string(), path: path.to_string(), msg: msg.to_string() }
    }
}

// close(2)'s own answer, which is where a network or FUSE mount reports a write it could not finish.
// Dropping a File throws that answer away, and File::flush is a no-op, so nothing else ever read it.
pub fn close_file(file: std::fs::File) -> std::io::Result<()> {
    // Linux frees the descriptor whatever close answers, so a failed close is never retried.
    let closed = unsafe { close(file.into_raw_fd()) };
    let refused = (closed != 0).then(std::io::Error::last_os_error);
    #[cfg(test)]
    if let Some(errno) = CLOSE_FAULT.with(|v| v.get()) {
        return Err(std::io::Error::from_raw_os_error(errno));
    }
    refused.map_or(Ok(()), Err)
}

// A regular file of exactly `len` bytes at `at`, looked up by name each time. A short one is waited
// for, because an upload may still be running behind a close that already answered.
pub fn await_landed(at: &Path, len: u64, cancel: &AtomicBool) -> Result<(), Unlanded> {
    let patience = LANDING_FLOOR + Duration::from_secs(len / SLOWEST_BYTES_PER_SECOND);
    #[cfg(test)]
    let patience = PATIENCE.with(|v| v.get()).unwrap_or(patience);
    let deadline = Instant::now() + patience;
    loop {
        match fresh_len(at) {
            Ok(Some(have)) if have == len => return Ok(()),
            Ok(None) => return Err(Unlanded::Short),
            Ok(Some(_)) => {}
            Err(e) => return Err(Unlanded::Failed(e)),
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Unlanded::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Unlanded::Short);
        }
        std::thread::sleep(RECHECK);
    }
}

// None for anything but a regular file: a link or a directory at the name is not the file that was written.
fn fresh_len(at: &Path) -> std::io::Result<Option<u64>> {
    let meta = at.symlink_metadata()?;
    if !meta.is_file() {
        return Ok(None);
    }
    #[cfg(test)]
    if SHORT_LOOKS.with(|v| v.get()) > 0 {
        SHORT_LOOKS.with(|v| v.set(v.get() - 1));
        return Ok(Some(meta.len().saturating_sub(1)));
    }
    Ok(Some(meta.len()))
}

#[cfg(test)]
thread_local! {
    static CLOSE_FAULT: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    static SHORT_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PATIENCE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

// Sample input: test_fail_closes(Some(5)) makes every close on this thread close and then answer EIO.
#[cfg(test)]
pub fn test_fail_closes(errno: Option<i32>) {
    CLOSE_FAULT.with(|v| v.set(errno));
}

// Sample input: test_short_looks(2, None) shows the next two fresh looks one byte short, as gvfs does
// mid-upload; a Some patience replaces the real ten seconds for a landing that is never to arrive.
#[cfg(test)]
pub fn test_short_looks(looks: usize, patience: Option<Duration>) {
    SHORT_LOOKS.with(|v| v.set(looks));
    PATIENCE.with(|v| v.set(patience));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::testdir::TestDir;
    use std::io::Write;

    fn still() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn a_whole_file_lands_at_once_and_a_checked_close_of_a_good_file_is_ok() {
        let d = TestDir::new("landedwhole");
        let at = d.join("a.bin");
        let mut f = std::fs::File::create(&at).unwrap();
        f.write_all(b"12345").unwrap();
        close_file(f).expect("a local close answers 0");
        let t = Instant::now();
        await_landed(&at, 5, &still()).expect("all five bytes are there");
        assert!(t.elapsed() < RECHECK, "a file that is whole is never waited for");
    }

    // The waiting is real here: another thread finishes the file while this one looks for it.
    #[test]
    fn a_file_still_arriving_is_waited_for_and_one_that_never_does_is_short() {
        let d = TestDir::new("landedlate");
        let at = d.join("late.bin");
        std::fs::write(&at, b"123").unwrap();
        let late = at.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            std::fs::OpenOptions::new().append(true).open(late).unwrap().write_all(b"45").unwrap();
        });
        await_landed(&at, 5, &still()).expect("the last two bytes arrived while it was waited for");
        writer.join().unwrap();

        test_short_looks(0, Some(Duration::from_millis(120)));
        let short = await_landed(&at, 6, &still());
        test_short_looks(0, None);
        assert!(matches!(short, Err(Unlanded::Short)), "five bytes are never six: {short:?}");
    }

    #[test]
    fn a_name_that_is_not_a_regular_file_never_lands_and_a_missing_one_is_its_own_error() {
        let d = TestDir::new("landedkind");
        let dir = d.dir("folder");
        assert!(matches!(await_landed(&dir, 0, &still()), Err(Unlanded::Short)));
        let link = d.join("link");
        std::os::unix::fs::symlink(d.file("target", "12345"), &link).unwrap();
        assert!(matches!(await_landed(&link, 5, &still()), Err(Unlanded::Short)), "a link to a whole file is not that file");
        let missing = await_landed(&d.join("gone"), 5, &still());
        assert!(matches!(&missing, Err(Unlanded::Failed(e)) if e.kind() == std::io::ErrorKind::NotFound), "{missing:?}");
    }

    #[test]
    fn a_cancel_ends_the_wait_and_each_refusal_has_its_own_words() {
        let d = TestDir::new("landedcancel");
        let at = d.file("a.bin", "123");
        let t = Instant::now();
        let cancelled = await_landed(&at, 5, &AtomicBool::new(true));
        assert!(matches!(cancelled, Err(Unlanded::Cancelled)) && t.elapsed() < Duration::from_secs(1), "{cancelled:?}");
        assert_eq!(Unlanded::Cancelled.error("copy", &at).msg, "cancelled");
        let short = Unlanded::Short.error("copy", &at);
        assert_eq!((short.where_.as_str(), short.msg.as_str()), ("copy", FILE_UNCONFIRMED));
        assert_eq!(short.path, at.to_string_lossy());
        let failed = Unlanded::Failed(std::io::Error::from_raw_os_error(5)).error("copy", &at);
        assert!(failed.msg.to_lowercase().contains("input/output"), "close's own error is what is said: {}", failed.msg);
    }
}
