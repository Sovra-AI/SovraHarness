//! Which file systems a listed folder is read through.
//!
//! On Linux one folder can contain others that live elsewhere: the kernel's own view
//! of running programs, app images, network drives. Only ordinary disks are read on
//! the way down. Whatever is left out is named in the scan report, and a person can
//! still include it by adding that folder directly.
//!
//! macOS and Windows are not judged: there every folder counts as the same place.

use std::path::Path;

use cap_std::fs::Dir;

/// Kernel views, not saved files. `/proc/<pid>/environ` alone holds the passwords and
/// keys running programs were started with.
const KERNEL: &[u32] = &[
    0x0000_9fa0, // proc
    0x6265_6572, // sysfs
    0x0027_e0eb, // cgroup
    0x6367_7270, // cgroup2
    0x6462_6720, // debugfs
    0x7472_6163, // tracefs
    0x7363_6673, // securityfs
    0x0000_1cd1, // devpts
    0x6265_6570, // configfs
    0xcafe_4a11, // bpf
    0x6165_676c, // pstore
    0xde5e_81e4, // efivarfs
    0x1980_0202, // mqueue
    0x9584_58f6, // hugetlbfs
    0x6573_5543, // fusectl
    0x4249_4e4d, // binfmt_misc
    0x6e73_6673, // nsfs
    0xf97c_ff8c, // selinuxfs
    0x4341_5d53, // smackfs
    0x6759_6969, // rpc_pipefs
    0x6e66_7364, // nfsd
    0x0765_5821, // resctrl
    0xabba_1974, // xenfs
];

/// Read-only app and disc images.
const IMAGES: &[u32] = &[
    0x7371_7368, // squashfs
    0x0000_9660, // iso9660
    0xe0f5_e1e2, // erofs
    0x28cd_3d45, // cramfs
    0x1501_3346, // udf
    0x0000_7275, // romfs
];

/// Ordinary disks that, like virtual file systems, have no device number of their own.
const DISKS: &[u32] = &[
    0x9123_683e, // btrfs
    0x2fc1_2fc1, // zfs
    0xca45_1a4e, // bcachefs
    0x0000_f15f, // ecryptfs
];

/// Where the kernel's views are always found.
#[cfg(target_os = "linux")]
pub(super) const KERNEL_FOLDERS: &[&str] = &["/proc", "/sys"];
#[cfg(not(target_os = "linux"))]
pub(super) const KERNEL_FOLDERS: &[&str] = &[];

/// Said when a person lists one of the kernel's folders itself.
pub(super) const REFUSED: &str = "This folder is the system's own live view of running programs and devices. It holds no saved files and can show passwords, so Sovra does not read it. Choose a folder with your own files.";

/// Why a folder on another file system is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeftOut {
    Kernel,
    Image,
    Elsewhere,
}

impl LeftOut {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Kernel => {
                "The system's own live view of running programs and devices. It holds no saved files and can show passwords, so Sovra leaves it out."
            }
            Self::Image => "A read-only app or disc image. Add this folder directly to include it.",
            Self::Elsewhere => {
                "A network drive, connected service or temporary storage. Add this folder directly to include it."
            }
        }
    }
}

/// The file system a folder lives on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Device(u64);

/// Judges each folder of one walk against the folder the person listed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mounts {
    listed: Device,
    kind: u32,
}

impl Mounts {
    pub(super) fn new(listed: &Dir) -> Self {
        Self {
            listed: device(listed).unwrap_or(Device(0)),
            kind: kind(listed),
        }
    }

    pub(super) fn listed(&self) -> Device {
        self.listed
    }

    /// The device of a folder opened from one on `parent`, or why it is left out.
    pub(super) fn enter(&self, parent: Device, folder: &Dir) -> Result<Device, LeftOut> {
        let here = device(folder).unwrap_or(parent);
        if here == parent {
            return Ok(here);
        }
        judge(kind(folder), unnamed(here), self.kind).map_or(Ok(here), Err)
    }
}

/// Whether a folder is one of the kernel's views, which cannot be listed at all.
pub(super) fn is_kernel(folder: &Dir) -> bool {
    KERNEL.contains(&kind(folder))
}

/// Each kernel folder a listed folder contains, as a path inside it. The listed
/// folder is itself one when the path is empty.
pub(super) fn kernel_folders_in(listed: &Path) -> impl Iterator<Item = String> {
    KERNEL_FOLDERS.iter().filter_map(move |folder| {
        let folder = Path::new(folder);
        if listed.starts_with(folder) {
            return Some(String::new());
        }
        let inside = folder.strip_prefix(listed).ok()?;
        inside.to_str().map(str::to_owned)
    })
}

/// `unnamed`: the file system has no block device behind it. That covers everything
/// virtual, networked or in memory, and also a few disk formats, named in [`DISKS`].
/// A nested share of the same kind as the listed folder is part of what was asked for.
fn judge(kind: u32, unnamed: bool, listed: u32) -> Option<LeftOut> {
    if KERNEL.contains(&kind) {
        Some(LeftOut::Kernel)
    } else if IMAGES.contains(&kind) {
        Some(LeftOut::Image)
    } else if unnamed && !DISKS.contains(&kind) && (kind == 0 || kind != listed) {
        Some(LeftOut::Elsewhere)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn device(folder: &Dir) -> Option<Device> {
    use cap_fs_ext::MetadataExt as _;
    folder.dir_metadata().ok().map(|found| Device(found.dev()))
}

#[cfg(target_os = "linux")]
fn unnamed(device: Device) -> bool {
    nix::sys::stat::major(device.0) == 0
}

/// The number that names a file system's type; zero when it cannot be told.
#[cfg(target_os = "linux")]
fn kind(folder: &Dir) -> u32 {
    nix::sys::statfs::fstatfs(folder).map_or(0, |found| {
        // The field's width and sign depend on the processor; the number has 32 bits.
        let number = i128::from(found.filesystem_type().0) & 0xffff_ffff;
        u32::try_from(number).unwrap_or(0)
    })
}

#[cfg(not(target_os = "linux"))]
fn device(_: &Dir) -> Option<Device> {
    None
}

#[cfg(not(target_os = "linux"))]
fn unnamed(_: Device) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
fn kind(_: &Dir) -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXT4: u32 = 0xef53;
    const BTRFS: u32 = 0x9123_683e;
    const NFS: u32 = 0x6969;
    const FUSE: u32 = 0x6573_5546;
    const TMPFS: u32 = 0x0102_1994;
    const PROC: u32 = 0x9fa0;
    const SQUASHFS: u32 = 0x7371_7368;

    #[test]
    fn only_ordinary_disks_and_shares_like_the_listed_one_are_read_on_the_way_down() {
        for (kind, unnamed, listed, expected) in [
            (EXT4, false, EXT4, None),
            (FUSE, false, EXT4, None), // an NTFS disk
            (BTRFS, true, EXT4, None),
            (BTRFS, true, BTRFS, None),
            (PROC, true, EXT4, Some(LeftOut::Kernel)),
            (PROC, true, PROC, Some(LeftOut::Kernel)),
            (SQUASHFS, false, EXT4, Some(LeftOut::Image)),
            (NFS, true, EXT4, Some(LeftOut::Elsewhere)),
            (NFS, true, NFS, None),
            (FUSE, true, EXT4, Some(LeftOut::Elsewhere)),
            (TMPFS, true, EXT4, Some(LeftOut::Elsewhere)),
            // Not able to tell what it is: never assume it is a disk.
            (0, true, 0, Some(LeftOut::Elsewhere)),
            (0, false, EXT4, None),
        ] {
            assert_eq!(
                judge(kind, unnamed, listed),
                expected,
                "{kind:#x} unnamed={unnamed} listed={listed:#x}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_folders_are_found_inside_and_above_a_listed_folder() {
        let inside = |path: &str| kernel_folders_in(Path::new(path)).collect::<Vec<_>>();
        assert_eq!(inside("/"), ["proc", "sys"]);
        assert_eq!(inside("/proc"), [""]);
        assert_eq!(inside("/sys/devices"), [""]);
        assert_eq!(inside("/home/mira"), [] as [String; 0]);
        // Only names and types are looked at, never what is inside.
        let open = |path| Dir::open_ambient_dir(path, cap_std::ambient_authority()).unwrap();
        let mounts = Mounts::new(&open("/"));
        assert!(is_kernel(&open("/proc")) && !is_kernel(&open("/")));
        assert_eq!(
            mounts.enter(mounts.listed(), &open("/proc")),
            Err(LeftOut::Kernel)
        );
        assert_eq!(
            mounts.enter(mounts.listed(), &open("/")),
            Ok(mounts.listed())
        );
    }
}
