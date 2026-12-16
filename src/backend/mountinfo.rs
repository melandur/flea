// The /proc/self/mountinfo parser: the filesystem type of the mount that owns a path, from a body the caller has read.
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

// Sample: `2 1 0:9 / /home/pi/My\040Drive rw - fuse.rclone remote: rw`; longest enclosing mount wins after octal unescaping.
pub(crate) fn mount_type_in(path: &Path, body: &str) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for (mount, kind) in body.lines().filter_map(mount_and_kind) {
        if !path.starts_with(&mount) {
            continue;
        }
        let depth = mount.components().count();
        if best.as_ref().map(|(old, _)| depth >= *old).unwrap_or(true) {
            best = Some((depth, kind));
        }
    }
    best.map(|(_, kind)| kind.to_string())
}

// One line's mount point, decoded, and its filesystem type; None for a line that carries neither.
fn mount_and_kind(line: &str) -> Option<(PathBuf, &str)> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let split = fields.iter().position(|field| *field == "-")?;
    if fields.len() <= split + 1 || fields.len() < 5 {
        return None;
    }
    Some((PathBuf::from(OsString::from_vec(unescape(fields[4]))), fields[split + 1]))
}

// A mount whose server can simply stop answering. A walk's deadline is checked between entries, so
// one getdents or stat that never returns is not bounded by it at all: /home/melandur/TresoritDrive
// (fuse.tresoritfs) burned the whole ceiling on every visit and `du` on it does not finish in 25 s.
//
// Named rather than taken by a `fuse.` prefix, which was the first shape of this and refused every
// local FUSE filesystem with it: mergerfs, gocryptfs, bindfs and squashfuse are bounded, and a home
// on one would have shown no folder size at all. An unlisted slow mount is not a hazard any more,
// only slow: it costs one deadline, off the loop, and a partial answer is never remembered.
pub(crate) fn is_unbounded(kind: &str) -> bool {
    matches!(
        kind,
        "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "afs" | "ceph" | "glusterfs" | "davfs" | "ftp"
            | "sshfs"
            | "fuse.sshfs"
            | "fuse.rclone"
            | "fuse.s3fs"
            | "fuse.davfs2"
            | "fuse.tresoritfs"
            | "fuse.dropbox"
            | "fuse.onedriver"
            | "fuse.mega"
            | "fuse.gvfsd-fuse"
            | "fuse.portal"
    )
}

// An automount point with nothing mounted on it yet. Opening one is what mounts it, so a walk that
// only passes by must never open it: a folder size or a search is not a request to mount a share.
pub(crate) const AUTOFS: &str = "autofs";

// Kernel interfaces drawn as directories, where nothing a search looks for lives, and autofs with
// them for the reason above. The list is upstream's, from its own search walk.
pub(crate) fn is_virtual(kind: &str) -> bool {
    matches!(
        kind,
        "proc" | "sysfs" | "devtmpfs" | "devpts" | "cgroup" | "cgroup2" | "pstore" | "bpf" | "tracefs"
            | "debugfs" | "securityfs" | "configfs" | "efivarfs" | "hugetlbfs" | "mqueue" | "autofs"
            | "rpc_pipefs"
    )
}

// Every mount point whose VISIBLE filesystem `wanted` accepts. Two mounts can share one point, an
// automount and what it mounted over itself, and the later line is the one a walk would enter:
// measured here, /proc/sys/fs/binfmt_misc is autofs on line 13 of this box's table and binfmt_misc on
// line 20. The order of the answer is not the table's.
pub(crate) fn mount_points(body: &str, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut visible: std::collections::HashMap<PathBuf, &str> = std::collections::HashMap::new();
    for (mount, kind) in body.lines().filter_map(mount_and_kind) {
        visible.insert(mount, kind);
    }
    visible.into_iter().filter(|(_, kind)| wanted(kind)).map(|(mount, _)| mount).collect()
}

// Those of them strictly below `real`, each relative to it, which is how a walk of `real` meets them.
// Sample input: real /mnt with idle automounts at /mnt/nas and /srv/x answers ["nas"].
pub(crate) fn mounts_below(real: &Path, body: &str, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let below = |mount: PathBuf| mount.strip_prefix(real).ok().filter(|rest| !rest.as_os_str().is_empty()).map(Path::to_path_buf);
    mount_points(body, wanted).into_iter().filter_map(below).collect()
}

// Sample dev: makedev(8,17) is 0x811 and answers "8:17"; the glibc major/minor packing, see sys/sysmacros.h.
fn dev_majmin(dev: u64) -> String {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xffff_f000);
    let minor = (dev & 0xff) | ((dev >> 12) & 0xffff_ff00);
    format!("{major}:{minor}")
}

// Sample input: dev 0x811 against a line carrying "8:17 ... - vfat ..." answers Some("vfat"). A btrfs
// subvolume answers None, because its st_dev is one the mount table never prints.
pub(crate) fn fstype_for_dev(dev: u64, body: &str) -> Option<String> {
    let want = dev_majmin(dev);
    body.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let split = fields.iter().position(|field| *field == "-")?;
        if fields.get(2) != Some(&want.as_str()) {
            return None;
        }
        fields.get(split + 1).map(|fstype| fstype.to_string())
    })
}

fn unescape(field: &str) -> Vec<u8> {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match octal_byte(bytes, i) {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    out
}

// Sample: `\040` is a space. Summed wide and refused above 255, because `\400` overflows a u8 mid-sum.
fn octal_byte(bytes: &[u8], i: usize) -> Option<u8> {
    if bytes[i] != b'\\' || i + 3 >= bytes.len() {
        return None;
    }
    let digits = &bytes[i + 1..=i + 3];
    if !digits.iter().all(|b| (b'0'..=b'7').contains(b)) {
        return None;
    }
    u8::try_from(digits.iter().fold(0u32, |value, b| value * 8 + u32::from(b - b'0'))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepest_mount_identifies_rclone_and_decodes_its_path() {
        let info = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                    2 1 0:9 / /home/pi/My\\040Drive rw - fuse.rclone remote: rw\n\
                    3 2 0:10 / /home/pi/My\\040Drive/nested rw - tmpfs tmpfs rw\n";
        assert_eq!(
            mount_type_in(Path::new("/home/pi/My Drive/file"), info).as_deref(),
            Some("fuse.rclone")
        );
        assert_eq!(
            mount_type_in(Path::new("/home/pi/My Drive/nested/file"), info).as_deref(),
            Some("tmpfs")
        );
        assert_eq!(
            mount_type_in(Path::new("/elsewhere"), info).as_deref(),
            Some("ext4")
        );
    }

    #[test]
    fn a_device_lookup_names_the_fstype_for_the_slow_pass_gate() {
        let info = "1 0 8:1 / / rw - ext4 /dev/a rw\n\
                    30 1 8:17 / /media/stick rw - vfat /dev/sdb1 rw\n\
                    31 1 0:45 / /media/nas rw - nfs nas:/share rw\n\
                    32 1 0:46 / /media/cloud rw shared:7 - fuse.rclone remote: rw\n";
        // Sample dev numbers: makedev(8,17) is 0x811, makedev(0,45) is 45.
        assert_eq!(fstype_for_dev(0x811, info).as_deref(), Some("vfat"));
        assert_eq!(fstype_for_dev(45, info).as_deref(), Some("nfs"));
        assert_eq!(fstype_for_dev(46, info).as_deref(), Some("fuse.rclone"));
        assert_eq!(fstype_for_dev(0x812, info), None);
        assert_eq!(fstype_for_dev(0x811, "junk\n8:17\n"), None);
    }

    // The two binfmt_misc lines are this box's own, shortened: an automount with what it mounted.
    #[test]
    fn a_mount_point_is_judged_by_the_filesystem_on_top_of_it() {
        let info = "28 1 0:26 / /proc rw - proc proc rw\n\
                    41 28 0:40 / /proc/sys/fs/binfmt_misc rw shared:13 - autofs systemd-1 rw,direct\n\
                    48 41 0:43 / /proc/sys/fs/binfmt_misc rw shared:19 - binfmt_misc binfmt_misc rw\n\
                    60 1 0:50 / /mnt/idle\\040share rw - autofs systemd-1 rw,direct\n\
                    61 1 0:51 / /mnt/data rw - autofs systemd-1 rw,direct\n\
                    62 61 8:17 / /mnt/data rw - ext4 /dev/sdb1 rw\n\
                    63 1 0:52 / /mnt/nas rw - nfs4 nas:/x rw\n";
        let mut idle = mount_points(info, |kind| kind == AUTOFS);
        idle.sort();
        assert_eq!(idle, [PathBuf::from("/mnt/idle share")], "only the automount nothing is mounted on");
        let mut closed = mount_points(info, |kind| is_unbounded(kind) || is_virtual(kind));
        closed.sort();
        assert_eq!(closed, ["/mnt/idle share", "/mnt/nas", "/proc"].map(PathBuf::from));
        assert_eq!(mount_type_in(Path::new("/mnt/data/films"), info).as_deref(), Some("ext4"));
        assert_eq!(mount_type_in(Path::new("/mnt/idle share"), info).as_deref(), Some("autofs"));
        assert!(mount_points("junk\n", |_| true).is_empty());
        let mut below = mounts_below(Path::new("/mnt"), info, |_| true);
        below.sort();
        assert_eq!(below, ["data", "idle share", "nas"].map(PathBuf::from), "relative, and never the root itself");
        assert!(mounts_below(Path::new("/mnt/nas"), info, |_| true).is_empty(), "a mount is not below itself");
    }

    #[test]
    fn a_local_filesystem_is_neither_unbounded_nor_virtual() {
        for kind in ["btrfs", "ext4", "xfs", "vfat", "tmpfs", "fuse.mergerfs", "fuse.gocryptfs"] {
            assert!(!is_unbounded(kind) && !is_virtual(kind), "{kind} holds files and is walked");
        }
        assert!(is_virtual(AUTOFS) && !is_unbounded(AUTOFS));
        assert!(is_unbounded("fuse.tresoritfs") && is_unbounded("nfs4") && is_virtual("proc") && is_virtual("sysfs"));
    }

    #[test]
    fn malformed_mountinfo_is_ignored() {
        assert_eq!(mount_type_in(Path::new("/home/pi"), "junk\n"), None);
    }

    // The kernel escapes only \040, \011, \012 and \134, but this is a parser at a trust boundary.
    #[test]
    fn an_octal_escape_above_255_is_refused_rather_than_overflowing() {
        assert_eq!(unescape("\\040"), b" ".to_vec());
        assert_eq!(unescape("\\134"), b"\\".to_vec());
        assert_eq!(unescape("\\400"), b"\\400".to_vec());
        assert_eq!(unescape("\\777"), b"\\777".to_vec());
    }
}
