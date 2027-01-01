// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Mounted file systems, from `/proc/self/mountinfo`: which of them the user browses (the root,
//! disks under `/media`, `/run/media` and `/mnt`, mounts in the home folder), which are on the
//! network, and their space (`statvfs`).

use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use arke_core::mounts::{Mount as CoreMount, Mounts};

/// One mounted file system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// Where it is mounted.
    pub point: PathBuf,
    /// Its type (`ext4`, `nfs4`, `fuse.sshfs`).
    pub fs_type: String,
    /// What is mounted: a device (`/dev/sda1`), a share (`//nas/media`, `nas:/export`), or a
    /// name the file system picks.
    pub source: String,
    /// The mount's options, with those of its file system and those for programs (`ro`,
    /// `x-gvfs-show`).
    pub options: Vec<String>,
}

/// Folders of the root that hold the user's disks and folders, where they are links: what is
/// mounted below one has its real place in the mount table (`/mnt` is `/var/mnt` on Fedora Atomic,
/// #2297). Read once: they are part of how the system is laid out.
static LINKED_TOPS: LazyLock<Vec<(PathBuf, PathBuf)>> = LazyLock::new(|| {
    ["/media", "/mnt", "/home"]
        .iter()
        .filter_map(|top| {
            let real = std::fs::canonicalize(top).ok()?;
            (real != Path::new(top)).then(|| (PathBuf::from(top), real))
        })
        .collect()
});

/// `path` with the folder of `links` it is in replaced by where that really is.
fn real_place(path: &Path, links: &[(PathBuf, PathBuf)]) -> PathBuf {
    links
        .iter()
        .find_map(|(link, real)| Some(real.join(path.strip_prefix(link).ok()?)))
        .unwrap_or_else(|| path.to_path_buf())
}

impl Mount {
    /// What the mount is called: by its `x-gvfs-name` option, as in GNOME Files, else the label of
    /// its disk. `None` for one with neither.
    pub fn name(&self) -> Option<String> {
        self.options
            .iter()
            .find_map(|o| o.strip_prefix("x-gvfs-name="))
            .map(|name| String::from_utf8_lossy(&super::uri::decode(name)).into_owned())
            .filter(|name| !name.is_empty())
            .or_else(|| device_label(&self.source))
    }

    /// Whether the files are on another machine.
    pub fn is_network(&self) -> bool {
        is_network_type(&self.fs_type)
    }

    /// Whether each file here has permissions of its own, so one marked as a program was made one.
    /// The disks of other systems (exFAT, NTFS) have none, and every file on them is marked so; what
    /// a server or a user's program (FUSE) says of its files need not be true.
    pub fn keeps_permissions(&self) -> bool {
        const KEEP: &[&str] = &[
            "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "zfs", "jfs", "reiserfs",
            "nilfs2", "tmpfs", "ramfs", "overlay", "squashfs", "erofs", "nfs", "nfs4",
        ];
        KEEP.contains(&self.fs_type.as_str())
    }

    /// Whether UDisks mounted it because a user asked, and not the system by itself: only then may
    /// the user want it unmounted. It notes so for `umount`.
    pub fn is_by_udisks(&self) -> bool {
        self.options.iter().any(|o| o == "uhelper=udisks2")
    }

    /// Whether a file manager lists it beside the places, as GVfs decides for GNOME: the root;
    /// disks the system mounts for the user (`/media`, `/run/media`) and those mounted in `/mnt`
    /// or the home folder; any mount marked `x-gvfs-show`. Never the system's own (`/proc`, a
    /// snap's image, `/boot`) nor a hidden folder.
    pub fn is_listed(&self, home: &Path) -> bool {
        self.is_listed_with(home, &LINKED_TOPS)
    }

    fn is_listed_with(&self, home: &Path, links: &[(PathBuf, PathBuf)]) -> bool {
        if self.options.iter().any(|o| o == "x-gvfs-hide") || is_system_type(&self.fs_type) {
            return false;
        }
        if self.point == Path::new("/") || self.options.iter().any(|o| o == "x-gvfs-show") {
            return true;
        }
        let hidden = self
            .point
            .components()
            .any(|c| c.as_os_str().as_bytes().first() == Some(&b'.'));
        let below = |top: &Path| {
            let real = real_place(top, links);
            [top, real.as_path()]
                .iter()
                .any(|top| self.point.starts_with(top) && self.point != *top)
        };
        let user_place = ["/media", "/run/media", "/mnt"]
            .iter()
            .any(|top| self.point == Path::new(top) || below(Path::new(top)))
            || (home != Path::new("/") && below(home));
        user_place && !hidden
    }
}

/// The file systems mounted now, in the order they were mounted (a later mount over the same
/// point hides the earlier). Empty when `/proc` can't be read.
pub fn mounts() -> Vec<Mount> {
    Mounts::read().map_or_else(
        |_| Vec::new(),
        |table| table.0.into_iter().map(Mount::from).collect(),
    )
}

/// The mount `path` is on: the one at the longest point that contains it. `path` should be
/// absolute and without symbolic links.
pub fn mount_of<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    // The last mount at a point is the one in use.
    mounts
        .iter()
        .rev()
        .filter(|m| path.starts_with(&m.point))
        .max_by_key(|m| m.point.as_os_str().len())
}

/// (free, total) bytes of the file system at `path`, as `df` shows them: free is what this user
/// may write. `None` when it can't be read. Can block on a network mount that doesn't answer.
pub fn space(path: &Path) -> Option<(u64, u64)> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is plain data; all zeros is a valid value, overwritten below.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `stat` is valid for writing for the call.
    if unsafe { libc::statvfs(path.as_ptr(), &raw mut stat) } != 0 {
        return None;
    }
    // All three are 64-bit on the 64-bit systems Arke runs on.
    let block = stat.f_frsize;
    Some((
        stat.f_bavail.saturating_mul(block),
        stat.f_blocks.saturating_mul(block),
    ))
}

/// The label of the device `source` (`/dev/sdb1`), from `/dev/disk/by-label`.
pub fn device_label(source: &str) -> Option<String> {
    let device = std::fs::canonicalize(source).ok()?;
    std::fs::read_dir("/dev/disk/by-label")
        .ok()?
        .flatten()
        .find(|link| std::fs::canonicalize(link.path()).is_ok_and(|to| to == device))
        .map(|link| udev_unescape(&link.file_name()))
}

/// The mounts in `text`, a mountinfo table: `arke_core::mounts` reads it, the one parser for the
/// index, the change service and this layer.
#[cfg(test)]
pub(super) fn parse(text: &[u8]) -> Vec<Mount> {
    Mounts::parse(text).0.into_iter().map(Mount::from).collect()
}

impl From<CoreMount> for Mount {
    fn from(mount: CoreMount) -> Self {
        Self {
            point: mount.point,
            fs_type: mount.fs_type,
            source: mount.source,
            options: mount.options,
        }
    }
}

/// Undoes udev's escapes in a link name: a character it can't use is `\xNN` (`My\x20Disk`).
fn udev_unescape(name: &OsStr) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = bytes
            .get(i + 2..i + 4)
            .filter(|_| bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'x'))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = code {
            out.push(byte);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// File systems on another machine.
fn is_network_type(fs_type: &str) -> bool {
    const NETWORK: [&str; 14] = [
        "nfs",
        "nfs4",
        "cifs",
        "smb3",
        "smbfs",
        "ncpfs",
        "afs",
        "9p",
        "ceph",
        "glusterfs",
        "davfs",
        "fuse.sshfs",
        "fuse.rclone",
        "fuse.gvfsd-fuse",
    ];
    NETWORK.contains(&fs_type)
}

/// File systems that hold the system's own state, not the user's files.
fn is_system_type(fs_type: &str) -> bool {
    const SYSTEM: [&str; 28] = [
        "proc",
        "sysfs",
        "devtmpfs",
        "devpts",
        "tmpfs",
        "ramfs",
        "securityfs",
        "cgroup",
        "cgroup2",
        "pstore",
        "efivarfs",
        "bpf",
        "autofs",
        "mqueue",
        "debugfs",
        "tracefs",
        "hugetlbfs",
        "fusectl",
        "configfs",
        "binfmt_misc",
        "squashfs",
        "overlay",
        "nsfs",
        "rpc_pipefs",
        "fuse.portal",
        "fuse.gvfsd-fuse",
        "fuse.snapfuse",
        "fuse.lxcfs",
    ];
    SYSTEM.contains(&fs_type)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{mount_of, parse, udev_unescape};

    const MOUNTINFO: &str = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw,errors=remount-ro
23 22 0:21 / /proc rw,nosuid shared:12 - proc proc rw
24 22 259:1 / /boot/efi rw,relatime shared:30 - vfat /dev/nvme0n1p1 rw,fmask=0077
25 22 8:17 / /mnt/hdd16tb_01 rw,relatime shared:31 - ext4 /dev/sdb1 rw
26 22 7:0 / /snap/bare/5 ro,nodev shared:32 - squashfs /dev/loop0 ro
27 22 8:33 / /media/me/My\\040Stick rw,nosuid shared:40 - vfat /dev/sdc1 rw,uid=1000
28 22 0:50 / /home/me/nas rw,relatime shared:41 - nfs4 nas:/export rw,vers=4.2
29 22 0:51 / /srv/data rw shared:42 master:1 - xfs /dev/sdd1 rw,x-gvfs-show
30 22 0:52 / /home/me/.cache/doc rw shared:43 - fuse.portal portal rw
31 22 8:49 / /mnt/.hidden rw shared:44 - ext4 /dev/sde1 rw
";

    /// Where every file is marked as a program, the mark says nothing.
    #[test]
    fn disks_of_other_systems_and_shares_keep_no_permissions() {
        let mounts = parse(MOUNTINFO.as_bytes());
        let keeps = |path: &str| {
            mount_of(&mounts, Path::new(path))
                .unwrap()
                .keeps_permissions()
        };
        assert!(keeps("/home/me/program") && keeps("/srv/data/a") && keeps("/home/me/nas/a"));
        assert!(!keeps("/media/me/My Stick/program"));
        assert!(!keeps("/home/me/.cache/doc/program"));
    }

    #[test]
    fn mountinfo_lines_give_their_mount() {
        let mounts = parse(MOUNTINFO.as_bytes());
        assert_eq!(mounts.len(), 10);
        let stick = &mounts[5];
        assert_eq!(stick.point, Path::new("/media/me/My Stick"));
        assert_eq!(stick.fs_type, "vfat");
        assert_eq!(stick.source, "/dev/sdc1");
        assert!(stick.options.iter().any(|o| o == "uid=1000"));
        // Optional fields (`master:1`) don't shift the rest.
        assert_eq!(mounts[7].fs_type, "xfs");
        assert!(mounts[6].is_network());
        assert!(!mounts[3].is_network());
    }

    #[test]
    fn the_user_sees_the_root_and_disks_but_not_the_system() {
        let home = Path::new("/home/me");
        let listed: Vec<_> = parse(MOUNTINFO.as_bytes())
            .into_iter()
            .filter(|m| m.is_listed(home))
            .map(|m| m.point)
            .collect();
        let expected = [
            "/",
            "/mnt/hdd16tb_01",
            "/media/me/My Stick",
            "/home/me/nas",
            "/srv/data",
        ];
        assert_eq!(listed, expected.map(std::path::PathBuf::from));
    }

    /// Fedora Atomic (Silverblue, Bazzite): `/mnt` and `/home` are links into `/var`.
    #[test]
    fn disks_are_listed_where_the_top_folders_are_links() {
        let mounts = parse(
            b"\
22 1 0:38 / / rw - btrfs /dev/sda3 rw
25 22 8:17 / /var/mnt/container-drive rw - ext4 /dev/sdb1 rw
26 22 8:33 / /var/home/me/data-drive rw - ext4 /dev/sdc1 rw
27 22 8:34 / /var/home/me rw - ext4 /dev/sdc2 rw
28 22 8:35 / /var/lib/containers rw - ext4 /dev/sdc3 rw
",
        );
        let link = |from: &str, to: &str| (from.into(), to.into());
        let links = [link("/mnt", "/var/mnt"), link("/home", "/var/home")];
        let listed = |home: &str, links: &[(PathBuf, PathBuf)]| -> Vec<String> {
            mounts
                .iter()
                .filter(|m| m.is_listed_with(Path::new(home), links))
                .map(|m| m.point.display().to_string())
                .collect()
        };
        let all = ["/", "/var/mnt/container-drive", "/var/home/me/data-drive"];
        assert_eq!(listed("/home/me", &links), all);
        assert_eq!(listed("/var/home/me", &links), all);
        assert_eq!(listed("/home/me", &[]), ["/"], "no links there");
    }

    #[test]
    fn a_mount_is_called_what_fstab_says() {
        let mut mount = parse(b"25 22 0:99 / /mnt/a rw - ext4 /dev/none-such rw\n").remove(0);
        assert_eq!(mount.name(), None);
        mount.options.push("x-gvfs-name=My%20Disk".to_owned());
        assert_eq!(mount.name().as_deref(), Some("My Disk"));
    }

    #[test]
    fn a_path_is_on_the_deepest_mount_holding_it() {
        let mounts = parse(MOUNTINFO.as_bytes());
        let on = |path: &str| mount_of(&mounts, Path::new(path)).map(|m| m.point.clone());
        assert_eq!(on("/home/me/nas/films/a.mkv"), Some("/home/me/nas".into()));
        assert_eq!(on("/home/me/notes.txt"), Some("/".into()));
        // A folder named like a mount point's start isn't inside it.
        assert_eq!(on("/mnt/hdd16tb_010"), Some("/".into()));
    }

    #[test]
    fn escapes_are_undone() {
        assert_eq!(udev_unescape("My\\x20Disk".as_ref()), "My Disk");
        assert_eq!(udev_unescape("a\\xZZ".as_ref()), "a\\xZZ");
    }
}
