//! How a file action reaches a folder, and one name inside it.
//!
//! Safety here comes from how things are opened, not from reading text. A
//! folder is opened one part at a time, each part from the part before it and
//! never through a link. A file is opened by its one name from the folder
//! that is open, never through a link, and what was opened is looked at
//! again before it is used. Nothing in this file builds a location out of a
//! folder and a name.

use std::io;

use cap_fs_ext::{
    DirExt as _, FollowSymlinks, MetadataExt as _, OpenOptionsFollowExt as _,
    OpenOptionsSyncExt as _,
};
use cap_std::fs::{Dir, File, Metadata, OpenOptions};
use sovra_core::workflows::{TextRule, in_quotes};

use super::Halt;
use super::faults::{Faults, Point};

/// Which folder on which disk something is, whatever it is called and however
/// it was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity {
    disk: u64,
    number: u64,
}

impl Identity {
    fn of(found: &Metadata) -> Self {
        Self {
            disk: found.dev(),
            number: found.ino(),
        }
    }

    /// The identity of what is at `path`, which is a real location with no
    /// link in it.
    pub(super) fn at(path: &std::path::Path) -> Option<Self> {
        let found = std::fs::metadata(path).ok()?;
        Some(Self {
            disk: found.dev(),
            number: found.ino(),
        })
    }
}

/// A folder a workflow names, held open.
#[derive(Debug)]
pub(super) struct Folder {
    pub(super) dir: Dir,
    /// Its full location, as the workflow wrote it.
    pub(super) location: String,
    /// Every folder from the top one down to this one, this one last.
    pub(super) trail: Vec<Identity>,
}

/// Why a folder was not opened.
#[derive(Debug)]
pub(super) enum NotOpened {
    /// It cannot be opened, for this reason.
    Refused(String),
    /// A link is on the way to it or at its end. Its real place is somewhere
    /// else, and a caller that knows how says where.
    ThroughLink,
}

impl Folder {
    /// The folder's own name, which is how a sentence shows it.
    pub(super) fn name(&self) -> &str {
        name_of(&self.location)
    }

    /// The full location of the folder called `name` inside this one.
    pub(super) fn location_of(&self, name: &str) -> String {
        if self.location.ends_with(std::path::MAIN_SEPARATOR) {
            format!("{}{name}", self.location)
        } else {
            format!("{}{}{name}", self.location, std::path::MAIN_SEPARATOR)
        }
    }
}

/// How a sentence shows the folder at `location`: `Paid` for
/// `/home/sam/Paid`. The top folder has no name and shows as it is written.
pub(super) fn name_of(location: &str) -> &str {
    match location.rsplit(std::path::MAIN_SEPARATOR).next() {
        Some(name) if !name.is_empty() => name,
        Some(_) | None => location,
    }
}

/// The top folder of `location` and the names under it, in order.
fn parts(location: &str) -> (&str, impl Iterator<Item = &str>) {
    // The rule a location passed first guarantees this shape: "/" and names on
    // a Mac or Linux computer, a drive such as "C:\" and names on Windows.
    let top = if cfg!(windows) { 3 } else { 1 };
    let (root, rest) = location.split_at(top.min(location.len()));
    (
        root,
        rest.split(std::path::MAIN_SEPARATOR)
            .filter(|part| !part.is_empty()),
    )
}

/// Opens the folder at `location`, following no link on the way and none at
/// the end.
pub(super) fn open_folder(location: &str) -> Result<Folder, NotOpened> {
    if let Err(why) = TextRule::FolderLocation.check(location) {
        return Err(NotOpened::Refused(format!(
            "The folder for this step is not one Sovra can open, because {why}."
        )));
    }
    let cannot = |error: &io::Error| NotOpened::Refused(could_not_open_folder(location, error));
    let (root, names) = parts(location);
    let mut dir = Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .map_err(|error| cannot(&error))?;
    let mut trail = vec![Identity::of(
        &dir.dir_metadata().map_err(|error| cannot(&error))?,
    )];
    for name in names {
        dir = match dir.open_dir_nofollow(name) {
            Ok(next) => next,
            Err(error) => return Err(why_no_folder(&dir, name, location, &error)),
        };
        // Asked of the folder that is open, not of its name.
        trail.push(Identity::of(
            &dir.dir_metadata().map_err(|error| cannot(&error))?,
        ));
    }
    Ok(Folder {
        dir,
        location: location.to_owned(),
        trail,
    })
}

/// Why the part `name` of `location` could not be opened as a folder. The
/// look is only for the words: the open that failed is what kept Sovra out.
fn why_no_folder(parent: &Dir, name: &str, location: &str, error: &io::Error) -> NotOpened {
    NotOpened::Refused(match look(parent, name) {
        Ok(Seen::Nothing) => format!("There is no folder at {}.", in_quotes(location)),
        Ok(Seen::Link) => return NotOpened::ThroughLink,
        Ok(Seen::File(_) | Seen::Other) => format!("{} is not a folder.", in_quotes(location)),
        Ok(Seen::Folder) | Err(_) => could_not_open_folder(location, error),
    })
}

fn could_not_open_folder(location: &str, error: &io::Error) -> String {
    tracing::debug!(kind = ?error.kind(), "a workflow folder could not be opened");
    match error.kind() {
        io::ErrorKind::NotFound => format!("There is no folder at {}.", in_quotes(location)),
        io::ErrorKind::PermissionDenied => {
            format!(
                "Sovra is not allowed to open the folder at {}.",
                in_quotes(location)
            )
        }
        _ => format!(
            "Sovra could not open the folder at {}.",
            in_quotes(location)
        ),
    }
}

/// What a name in a folder is, without following it anywhere.
#[derive(Debug)]
pub(super) enum Seen {
    Nothing,
    /// An ordinary file.
    File(Metadata),
    Folder,
    Link,
    /// A device, a pipe or anything else that is neither file nor folder.
    Other,
}

pub(super) fn look(dir: &Dir, name: &str) -> io::Result<Seen> {
    match dir.symlink_metadata(name) {
        Ok(found) if found.is_symlink() => Ok(Seen::Link),
        Ok(found) if found.is_dir() => Ok(Seen::Folder),
        Ok(found) if found.is_file() => Ok(Seen::File(found)),
        Ok(_) => Ok(Seen::Other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Seen::Nothing),
        Err(error) => Err(error),
    }
}

/// A file that was opened by its name from an open folder.
#[derive(Debug)]
pub(super) struct Opened {
    pub(super) file: File,
    /// What the open file is, asked of the file itself and not of its name.
    pub(super) found: Metadata,
}

/// Why `name` in `folder` is not a file Sovra will work on.
pub(super) fn not_a_file(seen: &Seen, name: &str, folder: &Folder) -> Option<String> {
    let place = folder.name();
    match seen {
        Seen::File(_) => None,
        Seen::Nothing => Some(format!(
            "There is no file called {} in {}.",
            in_quotes(name),
            in_quotes(place)
        )),
        Seen::Folder => Some(format!(
            "{} in {} is a folder, not a file.",
            in_quotes(name),
            in_quotes(place)
        )),
        Seen::Link => Some(format!(
            "{} in {} is a link to somewhere else, and Sovra does not follow \
             links.",
            in_quotes(name),
            in_quotes(place)
        )),
        Seen::Other => Some(format!(
            "{} in {} is not an ordinary file, so Sovra left it alone.",
            in_quotes(name),
            in_quotes(place)
        )),
    }
}

/// Opens the ordinary file called `name` directly inside `folder`, to read.
///
/// The name is looked at first so that a pipe or a device is never opened,
/// then opened without following a link, and then the open file itself is
/// asked what it is. A link swapped in between the look and the open is
/// refused by the open.
pub(super) fn open_file(folder: &Folder, name: &str, faults: &Faults) -> Result<Opened, Halt> {
    let cannot = |error: &io::Error| {
        tracing::debug!(kind = ?error.kind(), "a workflow file could not be opened");
        let place = folder.name();
        Halt::Refused(match error.kind() {
            io::ErrorKind::PermissionDenied => {
                format!(
                    "Sovra is not allowed to read {} in {}.",
                    in_quotes(name),
                    in_quotes(place)
                )
            }
            _ => format!(
                "Sovra could not open {} in {}.",
                in_quotes(name),
                in_quotes(place)
            ),
        })
    };
    let seen = look(&folder.dir, name).map_err(|error| cannot(&error))?;
    if let Some(why) = not_a_file(&seen, name, folder) {
        return Err(Halt::Refused(why));
    }
    faults.reach(Point::BeforeOpen)?;
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No).nonblock(true);
    let file = match folder.dir.open_with(name, &options) {
        Ok(file) => file,
        Err(error) => {
            // It was a file a moment ago. Say what it is now.
            let now = look(&folder.dir, name).map_err(|_| cannot(&error))?;
            return Err(
                not_a_file(&now, name, folder).map_or_else(|| cannot(&error), Halt::Refused)
            );
        }
    };
    let found = file.metadata().map_err(|error| cannot(&error))?;
    if !found.is_file() {
        return Err(Halt::Refused(format!(
            "{} in {} is not an ordinary file, so Sovra left it alone.",
            in_quotes(name),
            in_quotes(folder.name())
        )));
    }
    Ok(Opened { file, found })
}

/// Whether two looks saw one and the same file on the disk.
pub(super) fn same_file(one: &Metadata, other: &Metadata) -> bool {
    one.dev() == other.dev() && one.ino() == other.ino()
}

/// Whether the name `name` in `dir` is still the open file `found` describes.
pub(super) fn still_names(dir: &Dir, name: &str, found: &Metadata) -> bool {
    matches!(look(dir, name), Ok(Seen::File(now)) if same_file(&now, found))
}

/// Whether the name `name` in `dir` is still the open file `found` describes,
/// and nobody has written to it since. A file can be written anew without
/// becoming another one. Its size, its date and the time of its last change
/// then say so.
pub(super) fn still_as_found(dir: &Dir, name: &str, found: &Metadata) -> bool {
    matches!(
        look(dir, name),
        Ok(Seen::File(now))
            if same_file(&now, found)
                && now.len() == found.len()
                && now.modified().ok() == found.modified().ok()
                && last_changed_alike(&now, found)
    )
}

/// Whether the system noted the same last change for both. A program can set
/// a file's date back, and cannot set this back.
#[cfg(unix)]
fn last_changed_alike(one: &Metadata, other: &Metadata) -> bool {
    use cap_std::fs::MetadataExt as _;
    (one.ctime(), one.ctime_nsec()) == (other.ctime(), other.ctime_nsec())
}

/// Windows keeps such a time and nothing in the workspace reaches it yet. The
/// size and the date decide there.
#[cfg(not(unix))]
fn last_changed_alike(_one: &Metadata, _other: &Metadata) -> bool {
    true
}

/// Makes a new, empty file called `name` in `dir`, to write. It fails when
/// anything of that name is there, a link included.
///
/// Nobody but the person can read it while it is being written. What it may be
/// used for afterwards is set before it gets its own name. Windows has no such
/// thing to ask for here: there the folder decides from the start.
pub(super) fn create_new(dir: &Dir, name: &str) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    dir.open_with(name, &options)
}

/// Asks the disk to keep what was just renamed, made or removed in `dir`.
/// Not every system can do this for a folder, so a failure is let go.
pub(super) fn sync_folder(dir: &Dir) {
    if let Ok(same) = dir.try_clone() {
        let _ = same.into_std_file().sync_all();
    }
}

/// How giving a file a new name, without replacing anything, ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Placed {
    /// It has the new name and no longer has the old one.
    Done,
    /// It has the new name, and the old name could not then be taken away.
    Both,
    /// Something already has the new name. Nothing was changed.
    NameTaken,
    /// The two folders are on different disks. Nothing was changed.
    OtherDisk,
    /// The disk refused. Nothing was changed.
    Failed(io::ErrorKind),
}

/// Gives `from_name` in `from` the name `to_name` in `to`, in one step that
/// fails when `to_name` is taken. Both names are single names inside folders
/// that are open, so neither can lead anywhere else.
pub(super) fn place_new(
    from: &Dir,
    from_name: &str,
    to: &Dir,
    to_name: &str,
    faults: &Faults,
) -> Result<Placed, Halt> {
    if !faults.link_only()
        && let Some(placed) = rename_new(from, from_name, to, to_name)
    {
        return Ok(placed);
    }
    // Where the system has no rename that refuses to replace, a second name
    // for the same file is made, which also fails when the name is taken, and
    // the first name is then removed. Between the two the file has both.
    match from.hard_link(from_name, to, to_name) {
        Ok(()) => {
            faults.reach(Point::HasBothNames)?;
            // Many programs save by giving a new file the old name. One that
            // did so since is not what was placed, and is left alone.
            let still_both = matches!(
                (look(from, from_name), look(to, to_name)),
                (Ok(Seen::File(old)), Ok(Seen::File(new))) if same_file(&old, &new)
            );
            if faults.fails(Point::HasBothNames)
                || !still_both
                || from.remove_file(from_name).is_err()
            {
                Ok(Placed::Both)
            } else {
                Ok(Placed::Done)
            }
        }
        Err(error) => Ok(match error.kind() {
            io::ErrorKind::AlreadyExists => Placed::NameTaken,
            io::ErrorKind::CrossesDevices => Placed::OtherDisk,
            kind => Placed::Failed(kind),
        }),
    }
}

/// The rename that refuses to replace, where this system has one. `None`
/// means it has none here and the caller takes the other way.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn rename_new(from: &Dir, from_name: &str, to: &Dir, to_name: &str) -> Option<Placed> {
    use nix::errno::Errno;
    use nix::fcntl::{RenameFlags, renameat2};
    match renameat2(from, from_name, to, to_name, RenameFlags::RENAME_NOREPLACE) {
        Ok(()) => Some(Placed::Done),
        Err(Errno::EEXIST) => Some(Placed::NameTaken),
        Err(Errno::EXDEV) => Some(Placed::OtherDisk),
        // This disk or this system cannot do it in one step.
        Err(Errno::EINVAL | Errno::ENOSYS | Errno::EOPNOTSUPP) => None,
        Err(errno) => Some(Placed::Failed(io::Error::from(errno).kind())),
    }
}

// Untested on macOS and Windows: both go the two-name way above. Each has a
// rename that refuses to replace (`renamex_np`, `MoveFileExW`), and nothing
// in the workspace reaches either yet.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn rename_new(_from: &Dir, _from_name: &str, _to: &Dir, _to_name: &str) -> Option<Placed> {
    None
}

/// Gives `from_name` in `from` the name `to_name` in `to`, replacing an
/// ordinary file of that name. Only a move that was told to replace comes here.
pub(super) fn place_over(from: &Dir, from_name: &str, to: &Dir, to_name: &str) -> Placed {
    match from.rename(from_name, to, to_name) {
        Ok(()) => Placed::Done,
        Err(error) => match error.kind() {
            io::ErrorKind::CrossesDevices => Placed::OtherDisk,
            kind => Placed::Failed(kind),
        },
    }
}
