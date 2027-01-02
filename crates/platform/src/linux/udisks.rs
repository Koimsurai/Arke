// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Drives as UDisks2 (the disk service of GNOME, KDE and the rest) knows them: which physical
//! drive a mounted folder is on, whether it can be ejected, what an optical drive holds, and
//! ejecting it; and the volumes that aren't mounted ([`volumes`]), and mounting one ([`mount`]).
//! All of it is read from one `GetManagedObjects` call on the system bus, so
//! everything here that asks the bus is for a background thread; [`is_ejectable`] and
//! [`is_optical`] are the exceptions, which only read `/sys` and the mount table to be quick
//! enough for a menu.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::FileTypeExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use arke_core::net::{FailKind, LocationError, describe};
use parking_lot::Mutex;
use zbus::blocking::Connection;
use zbus::names::MemberName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::disks;
use super::mounts::{self, Mount};
use crate::DriveEvent;
use crate::disc::{DiscMedia, DriveFacts};
use crate::error::EjectError;

const NAME: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const LOOP: &str = "org.freedesktop.UDisks2.Loop";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// A block device (a disk, a partition, an unlocked encrypted volume) as far as mounting and
/// ejecting go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Block {
    /// Its object path.
    path: String,
    /// The drive it is on (its object path); none for a device that isn't on one.
    drive: Option<String>,
    /// For an unlocked encrypted volume, the encrypted device under it.
    backing: Option<String>,
    /// Where its file system is mounted.
    mounts: Vec<PathBuf>,
    /// Whether it is an encrypted device, which can be locked and unlocked.
    encrypted: bool,
    /// Its device file.
    device: PathBuf,
    /// The file system on it, when it has one that can be mounted; on an encrypted device what it
    /// says of itself while it is locked.
    file_system: Option<FileSystem>,
    /// Marked as not for the user: an EFI or a recovery partition.
    ignored: bool,
    /// Where `/etc/fstab` says it goes, with the options there.
    fstab: Option<Mount>,
    /// The user that attached it, for a loop device (an image file).
    attached_by: Option<u32>,
    /// The disk whose partition it is.
    disk: Option<String>,
}

/// What a file system says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FileSystem {
    label: String,
    uuid: String,
    size: u64,
}

/// A volume that isn't mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// Its device file (`/dev/nvme0n1p3`).
    pub device: PathBuf,
    /// Its name, if it has one.
    pub name: Option<String>,
    /// How big it is, in bytes.
    pub size: u64,
    /// Whether it is encrypted, and takes a password to be opened.
    pub locked: bool,
}

/// A physical drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "UDisks' own drive properties, each a yes or no"
)]
struct DriveInfo {
    /// Its object path.
    path: String,
    /// The name UDisks gives it (vendor, model, serial); empty when it has none.
    id: String,
    ejectable: bool,
    can_power_off: bool,
    optical: bool,
    media_available: bool,
    blank: bool,
    tracks: u32,
}

/// What UDisks said, reduced to what is used.
#[derive(Debug, Default)]
struct Model {
    blocks: Vec<Block>,
    drives: Vec<DriveInfo>,
}

/// What it takes to eject a drive, in the order it is done.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    /// Block devices whose file systems are unmounted.
    unmount: Vec<String>,
    /// Encrypted devices locked afterwards.
    lock: Vec<String>,
    /// The drive's object path.
    drive: String,
    /// What is done to the drive itself.
    action: Action,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Action {
    /// Take the disc or the medium out.
    #[default]
    Eject,
    /// Turn the drive off, which a stick or an external disk is safe to pull after.
    PowerOff,
    /// Neither is offered: unmounting was all there is.
    Nothing,
}

// What the bus gave, into the model.

fn text<'a>(props: &'a Props, name: &str) -> Option<&'a str> {
    match &**props.get(name)? {
        Value::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn flag(props: &Props, name: &str) -> bool {
    props
        .get(name)
        .is_some_and(|v| matches!(&**v, Value::Bool(true)))
}

/// An object path property; `None` for no object (`/`).
fn object(props: &Props, name: &str) -> Option<String> {
    match &**props.get(name)? {
        Value::ObjectPath(p) if p.as_str() != "/" => Some(p.as_str().to_owned()),
        _ => None,
    }
}

/// A path as UDisks gives one: a byte string that ends with a NUL. `None` for an empty one.
fn path_of(value: &Value<'_>) -> Option<PathBuf> {
    let bytes = match value {
        Value::Value(inner) => return path_of(inner),
        Value::Array(bytes) => bytes,
        _ => return None,
    };
    let bytes: Vec<u8> = bytes
        .inner()
        .iter()
        .filter_map(|b| match b {
            Value::U8(n) => Some(*n),
            _ => None,
        })
        .take_while(|&n| n != 0)
        .collect();
    (!bytes.is_empty()).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

/// The paths of a `MountPoints` property.
fn mount_points(props: &Props) -> Vec<PathBuf> {
    let Some(Value::Array(points)) = props.get("MountPoints").map(|v| &**v) else {
        return Vec::new();
    };
    points.inner().iter().filter_map(path_of).collect()
}

/// The `fstab` line among a block's `Configuration`, as the mount it would be.
fn fstab(props: &Props, device: &Path) -> Option<Mount> {
    let Value::Array(entries) = &**props.get("Configuration")? else {
        return None;
    };
    entries.inner().iter().find_map(|entry| {
        let Value::Structure(entry) = entry else {
            return None;
        };
        let [Value::Str(kind), Value::Dict(details)] = entry.fields() else {
            return None;
        };
        let detail = |wanted: &str| {
            details
                .iter()
                .find(|(key, _)| matches!(key, Value::Str(key) if key.as_str() == wanted))
                .and_then(|(_, value)| path_of(value))
        };
        (kind.as_str() == "fstab").then_some(())?;
        Some(Mount {
            point: detail("dir")?,
            fs_type: String::new(),
            source: device.to_string_lossy().into_owned(),
            options: detail("opts").map_or_default(|opts| {
                let opts = opts.to_string_lossy();
                opts.split(',').map(str::to_owned).collect()
            }),
        })
    })
}

/// Whether the file system on a block device can be mounted: not one disk of a pool, which says it
/// is a `..._member`.
fn is_mountable(props: &Props) -> bool {
    text(props, "IdUsage") == Some("filesystem")
        && text(props, "IdType").is_some_and(|kind| !kind.ends_with("_member"))
}

fn file_system(props: &Props) -> FileSystem {
    FileSystem {
        label: text(props, "IdLabel").unwrap_or_default().to_owned(),
        uuid: text(props, "IdUUID").unwrap_or_default().to_owned(),
        size: match props.get("Size").map(|v| &**v) {
            Some(Value::U64(size)) => *size,
            _ => 0,
        },
    }
}

fn media_compatibility(props: &Props) -> Vec<String> {
    match props.get("MediaCompatibility").map(|v| &**v) {
        Some(Value::Array(items)) => items
            .inner()
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Some(s.as_str().to_owned()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn model(objects: &Objects) -> Model {
    let mut model = Model::default();
    for (path, interfaces) in objects {
        if let Some(props) = interfaces.get(DRIVE) {
            let optical = flag(props, "Optical")
                || media_compatibility(props)
                    .iter()
                    .any(|m| m.starts_with("optical_"));
            model.drives.push(DriveInfo {
                path: path.as_str().to_owned(),
                id: text(props, "Id").unwrap_or_default().to_owned(),
                ejectable: flag(props, "Ejectable"),
                can_power_off: flag(props, "CanPowerOff"),
                optical,
                media_available: flag(props, "MediaAvailable"),
                blank: flag(props, "OpticalBlank"),
                tracks: match props.get("OpticalNumTracks").map(|v| &**v) {
                    Some(Value::U32(n)) => *n,
                    _ => 0,
                },
            });
        }
        if let Some(block) = interfaces.get(BLOCK) {
            let device = block.get("Device").and_then(|v| path_of(v));
            let device = device.unwrap_or_default();
            let encrypted = interfaces.contains_key(ENCRYPTED);
            let holds_files = interfaces.contains_key(FILESYSTEM) && is_mountable(block);
            model.blocks.push(Block {
                path: path.as_str().to_owned(),
                drive: object(block, "Drive"),
                backing: object(block, "CryptoBackingDevice"),
                mounts: interfaces.get(FILESYSTEM).map_or_default(mount_points),
                encrypted,
                file_system: (encrypted || holds_files).then(|| file_system(block)),
                ignored: flag(block, "HintIgnore"),
                fstab: fstab(block, &device),
                attached_by: interfaces.get(LOOP).and_then(|props| {
                    match props.get("SetupByUID").map(|v| &**v) {
                        Some(Value::U32(uid)) => Some(*uid),
                        _ => None,
                    }
                }),
                disk: interfaces
                    .get(PARTITION)
                    .and_then(|props| object(props, "Table")),
                device,
            });
        }
    }
    model
}

// What the model says.

impl Model {
    /// The drive `block` is on: its own, or that of the encrypted device under it.
    fn drive_of(&self, block: &Block) -> Option<&DriveInfo> {
        let mut at = block;
        // Encrypted devices stack at most a few deep.
        for _ in 0..4 {
            if let Some(drive) = &at.drive {
                return self.drives.iter().find(|d| d.path == *drive);
            }
            let under = at.backing.as_ref()?;
            at = self.blocks.iter().find(|b| b.path == *under)?;
        }
        None
    }

    /// The drive whose file system is mounted at `root`.
    fn drive_at(&self, root: &Path) -> Option<&DriveInfo> {
        let block = self
            .blocks
            .iter()
            .find(|b| b.mounts.iter().any(|m| m == root))?;
        self.drive_of(block)
    }

    /// Whether anything is mounted at `root`.
    fn is_mounted(&self, root: &Path) -> bool {
        self.blocks
            .iter()
            .any(|b| b.mounts.iter().any(|m| m == root))
    }

    /// Who attached the image `block` is, or is a partition of; `None` for a real disk.
    fn attached_by(&self, block: &Block) -> Option<u32> {
        block.attached_by.or_else(|| {
            let disk = block.disk.as_ref()?;
            self.blocks.iter().find(|b| b.path == *disk)?.attached_by
        })
    }

    /// The unlocked volume of the encrypted device `block`; `None` while it is locked.
    fn unlocked(&self, block: &Block) -> Option<&Block> {
        self.blocks
            .iter()
            .find(|b| b.backing.as_ref() == Some(&block.path))
    }

    /// The volumes the user could mount and hasn't, by device: those GNOME Files lists. Not what
    /// UDisks marks as the system's, what `fstab` puts where no file manager lists it
    /// ([`Mount::is_listed`]), nor an image another user (snapd, as root) attached. An encrypted
    /// one is its device while it is locked, and the volume on it once it isn't.
    fn volumes(&self, home: &Path, uid: u32) -> Vec<Volume> {
        // One file system can be on several disks (btrfs, bcachefs): it is mounted when any of
        // them says so, and is one volume when none does.
        let mut seen: Vec<&str> = self
            .blocks
            .iter()
            .filter(|b| !b.mounts.is_empty())
            .filter_map(|b| Some(b.file_system.as_ref()?.uuid.as_str()))
            .filter(|uuid| !uuid.is_empty())
            .collect();
        let mut blocks: Vec<&Block> = self.blocks.iter().collect();
        blocks.sort_by(|a, b| a.device.cmp(&b.device));
        let mut volumes = Vec::new();
        for block in blocks {
            let Some(fs) = &block.file_system else {
                continue;
            };
            if !block.mounts.is_empty()
                || block.ignored
                || self.unlocked(block).is_some()
                || seen.contains(&fs.uuid.as_str())
                || block.fstab.as_ref().is_some_and(|m| !m.is_listed(home))
                || self.attached_by(block).is_some_and(|by| by != uid)
            {
                continue;
            }
            if !fs.uuid.is_empty() {
                seen.push(&fs.uuid);
            }
            let label = (!fs.label.is_empty()).then(|| fs.label.clone());
            volumes.push(Volume {
                device: block.device.clone(),
                name: block.fstab.as_ref().and_then(Mount::name).or(label),
                size: fs.size,
                locked: block.encrypted,
            });
        }
        volumes
    }

    /// What ejecting the drive at `root` takes.
    fn plan(&self, root: &Path) -> Result<Plan, EjectError> {
        let drive = match self.drive_at(root) {
            Some(drive) => drive,
            None if self.is_mounted(root) => return Err(EjectError::NotFound),
            None => return Err(EjectError::NotDrive),
        };
        let ours: Vec<&Block> = self
            .blocks
            .iter()
            .filter(|b| self.drive_of(b).is_some_and(|d| d.path == drive.path))
            .collect();
        let unmount = ours
            .iter()
            .filter(|b| !b.mounts.is_empty())
            .map(|b| b.path.clone())
            .collect();
        let lock = ours
            .iter()
            .filter(|b| b.encrypted && self.unlocked(b).is_some())
            .map(|b| b.path.clone())
            .collect();
        let action = if drive.optical {
            Action::Eject
        } else if drive.can_power_off {
            Action::PowerOff
        } else if drive.ejectable {
            Action::Eject
        } else {
            Action::Nothing
        };
        Ok(Plan {
            unmount,
            lock,
            drive: drive.path.clone(),
            action,
        })
    }

    /// What unmounting the file system at `root` takes, with the others on its drive left as they
    /// are: an encrypted volume is locked again, as it was before it was opened.
    fn unmount_plan(&self, root: &Path) -> Result<Plan, EjectError> {
        let block = self
            .blocks
            .iter()
            .find(|b| b.mounts.iter().any(|m| m == root))
            .ok_or(EjectError::NotDrive)?;
        Ok(Plan {
            unmount: vec![block.path.clone()],
            lock: block.backing.iter().cloned().collect(),
            drive: String::new(),
            action: Action::Nothing,
        })
    }
}

impl DriveInfo {
    /// What the disc in the drive is.
    fn media(&self) -> DiscMedia {
        DiscMedia::from_facts(DriveFacts {
            optical: self.optical,
            media_present: self.media_available,
            volume_recognized: !self.blank,
            tracks: self.tracks,
        })
    }
}

// The bus.

fn model_now() -> zbus::Result<Model> {
    let bus = Connection::system()?;
    Ok(model(&objects(&bus)?))
}

fn objects(bus: &Connection) -> zbus::Result<Objects> {
    let reply = bus.call_method(
        Some(NAME),
        ROOT,
        Some(OBJECT_MANAGER),
        "GetManagedObjects",
        &(),
    )?;
    reply.body().deserialize::<Objects>()
}

/// Calls `method` of `interface` on the object `path`, with no options.
fn call(bus: &Connection, path: &str, interface: &str, method: &str) -> zbus::Result<()> {
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    bus.call_method(Some(NAME), path, Some(interface), method, &(options,))?;
    Ok(())
}

/// The volumes that aren't mounted, as [`watch`] read them last: at once, for the list of places,
/// which doesn't wait for the disk service.
pub fn volumes() -> Vec<Volume> {
    VOLUMES.lock().clone()
}

static VOLUMES: Mutex<Vec<Volume>> = Mutex::new(Vec::new());

/// Keeps [`volumes`] up to date from a thread of its own, and tells on `tx`
/// ([`DriveEvent::Changed`]) when they are others. Ends when the disk service can't be asked or
/// the receiver is gone.
pub(super) fn watch(tx: flume::Sender<DriveEvent>) {
    crate::spawn_thread("volumes", move || {
        let Ok(bus) = Connection::system() else {
            return;
        };
        // Listened to before the first read, so a change in between isn't missed.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .and_then(|rule| rule.path_namespace(ROOT));
        let Ok(signals) = rule.and_then(|rule| {
            zbus::blocking::MessageIterator::for_match_rule(rule.build(), &bus, None)
        }) else {
            return;
        };
        // One is enough to have the volumes read again, however many come meanwhile.
        let (news, heard) = flume::bounded(1);
        crate::spawn_thread("volume-signals", move || {
            for signal in signals.flatten() {
                if is_volume_news(&signal)
                    && matches!(
                        news.try_send(()),
                        Err(flume::TrySendError::Disconnected(()))
                    )
                {
                    return;
                }
            }
        });
        let home = crate::paths::home();
        // SAFETY: `getuid` takes nothing and cannot fail.
        let uid = unsafe { libc::getuid() };
        loop {
            match objects(&bus) {
                Ok(objects) => {
                    let now = model(&objects).volumes(&home, uid);
                    let changed = *VOLUMES.lock() != now;
                    *VOLUMES.lock() = now;
                    if changed && tx.send(DriveEvent::Changed).is_err() {
                        return;
                    }
                }
                Err(err) => {
                    log::info!("volumes that aren't mounted are not listed: {err}");
                    return;
                }
            }
            if heard.recv().is_err() {
                return;
            }
            std::thread::sleep(super::mount_watch::SETTLE);
        }
    });
}

/// Whether a signal of UDisks can mean another list of volumes: a device came or went, or what is
/// on one or where it is mounted changed. Not what drives report of their health.
fn is_volume_news(signal: &zbus::Message) -> bool {
    let header = signal.header();
    match header.member().map(MemberName::as_str) {
        Some("InterfacesAdded" | "InterfacesRemoved") => true,
        Some("PropertiesChanged") => signal
            .body()
            .deserialize::<(String, Props, Vec<String>)>()
            .is_ok_and(|(interface, ..)| [BLOCK, FILESYSTEM].contains(&interface.as_str())),
        _ => false,
    }
}

/// Mounts the volume whose device file is `device` and gives the folder it is at then; the folder
/// it is at when it is mounted already. `None` when `device` is no such file. An encrypted one is
/// unlocked first with the password `ask` gives, asked again (`true`) after a wrong one; `None`
/// leaves it locked. The system may ask for a password of its own, so this can take as long as the
/// user does: a background thread.
pub fn mount(
    device: &Path,
    ask: &dyn Fn(&Volume, bool) -> Option<String>,
) -> Option<io::Result<PathBuf>> {
    // Also for a link, such as those in `/dev/disk/by-label`.
    let device = std::fs::canonicalize(device).ok()?;
    if !std::fs::metadata(&device)
        .ok()?
        .file_type()
        .is_block_device()
    {
        return None;
    }
    // The volume on `device`, or on what it holds unlocked.
    let read = |bus: &Connection| -> zbus::Result<Option<Block>> {
        let model = model(&objects(bus)?);
        let block = model.blocks.iter().find(|b| b.device == device);
        Ok(block.map(|b| model.unlocked(b).unwrap_or(b)).cloned())
    };
    let mounted = || -> zbus::Result<Option<PathBuf>> {
        let bus = Connection::system()?;
        let Some(mut block) = read(&bus)?.filter(|b| b.file_system.is_some()) else {
            return Ok(None);
        };
        if block.encrypted {
            unlock(&bus, &block, ask)?;
            block = read(&bus)?.unwrap_or(block);
            if block.encrypted || block.file_system.is_none() {
                // Nothing to show on it by itself: the volumes of a disk group (LVM) in it are
                // listed on their own from now on.
                return Err(declined());
            }
        }
        if let Some(point) = block.mounts.into_iter().next() {
            return Ok(Some(point));
        }
        let done = match call_mount(&bus, &block.path, &[]) {
            // A volume that can't be written safely (Windows is hibernated on it) can still be
            // read.
            Err(err) if is_error(&err, "Failed") => {
                log::info!(
                    "{} not mounted, trying to read only: {err}",
                    device.display()
                );
                call_mount(&bus, &block.path, &["ro"]).map_err(|_read_only| err)
            }
            done => done,
        };
        match done {
            Ok(point) => Ok(Some(point)),
            // By another program, since it was looked at.
            Err(err) if is_error(&err, "AlreadyMounted") => read(&bus)?
                .and_then(|b| b.mounts.into_iter().next())
                .map_or(Err(err), |point| Ok(Some(point))),
            Err(err) => Err(err),
        }
    };
    mounted().map_err(|err| mount_error(&err)).transpose()
}

/// What it is for the user to close the question for a password.
fn declined() -> zbus::Error {
    zbus::Error::Failure(DECLINED.to_owned())
}

/// Not shown: what [`declined`] says, for [`mount_error`] to know it by.
const DECLINED: &str = "declined";

/// Unlocks the encrypted device `block` with the password `ask` gives.
fn unlock(
    bus: &Connection,
    block: &Block,
    ask: &dyn Fn(&Volume, bool) -> Option<String>,
) -> zbus::Result<()> {
    let about = block.file_system.clone().unwrap_or_default();
    let volume = Volume {
        device: block.device.clone(),
        name: (!about.label.is_empty()).then_some(about.label),
        size: about.size,
        locked: true,
    };
    let mut wrong = false;
    loop {
        let password = ask(&volume, wrong).ok_or_else(declined)?;
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        let args = (password.as_str(), options);
        match bus.call_method(
            Some(NAME),
            block.path.as_str(),
            Some(ENCRYPTED),
            "Unlock",
            &args,
        ) {
            Ok(_) => return Ok(()),
            // It has no error of its own for a wrong password.
            Err(err) if is_error(&err, "Failed") => {
                log::info!("{} not unlocked: {err}", block.device.display());
                wrong = true;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Has UDisks mount the file system on the block device `path` with `options`; where it is then.
fn call_mount(bus: &Connection, path: &str, options: &[&str]) -> zbus::Result<PathBuf> {
    let mut args: HashMap<&str, Value<'_>> = HashMap::new();
    if !options.is_empty() {
        args.insert("options", options.join(",").into());
    }
    let reply = bus.call_method(Some(NAME), path, Some(FILESYSTEM), "Mount", &(args,))?;
    Ok(PathBuf::from(reply.body().deserialize::<String>()?))
}

/// Whether `error` is UDisks's own error `name`.
fn is_error(error: &zbus::Error, name: &str) -> bool {
    matches!(error, zbus::Error::MethodError(full, _, _)
        if full.as_str().strip_prefix("org.freedesktop.UDisks2.Error.") == Some(name))
}

/// Why a volume wasn't mounted, as an error the list of a folder tells the user.
fn mount_error(error: &zbus::Error) -> io::Error {
    let refused = io::Error::from(io::ErrorKind::PermissionDenied);
    let left = matches!(error, zbus::Error::Failure(why) if why == DECLINED);
    if left || is_error(error, "NotAuthorizedDismissed") {
        // The user closed the question for a password.
        return LocationError {
            message: describe(&refused, false).0,
            kind: FailKind::Declined,
        }
        .into_io(io::ErrorKind::PermissionDenied);
    }
    if is_error(error, "NotAuthorized") || is_error(error, "NotAuthorizedCanObtain") {
        return refused;
    }
    match error {
        zbus::Error::MethodError(_, Some(detail), _) if !detail.is_empty() => {
            io::Error::other(detail.clone())
        }
        other => io::Error::other(other.to_string()),
    }
}

/// The error UDisks answered with, as the reason the user is told. A drive in use is the one
/// failure with a name of its own.
fn eject_error(error: &zbus::Error) -> EjectError {
    match error {
        zbus::Error::MethodError(name, detail, _) => match name.as_str() {
            "org.freedesktop.UDisks2.Error.DeviceBusy" => EjectError::Busy,
            // No UDisks on the bus (a server, a minimal desktop).
            "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner" => EjectError::NotFound,
            _ => EjectError::Shell(
                detail
                    .clone()
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| name.as_str().to_owned()),
            ),
        },
        other => EjectError::Shell(other.to_string()),
    }
}

/// A file system mounted at `points` is in use: by the programs that have something open there
/// or run there, as GNOME's "Volume is busy" names them; [`EjectError::Busy`] when none of the
/// user's own does (another user's program, the kernel's swap or loop device).
fn busy_by<'a>(points: impl Iterator<Item = &'a PathBuf>) -> EjectError {
    let mut names: Vec<String> = Vec::new();
    for point in points {
        for holder in crate::linux::open_files::holders(point) {
            if !names.contains(&holder.app) {
                names.push(holder.app);
            }
        }
    }
    if names.is_empty() {
        EjectError::Busy
    } else {
        EjectError::BusyBy {
            name: names.join(", "),
        }
    }
}

/// Whether `error` is UDisks saying the file system was not mounted: unmounting what is already
/// unmounted is what was asked for.
fn is_not_mounted(error: &zbus::Error) -> bool {
    is_error(error, "NotMounted")
}

/// Ejects the drive the folder mounted at `root` is on: every file system on the drive is
/// unmounted (the system may ask for the user's password), encrypted volumes are locked, and the
/// drive is ejected, or powered off when it can be and isn't optical. [`EjectError::Busy`] when a
/// file system is in use. Of a drive that stays in the computer only the file system at `root` is
/// unmounted: the system runs from the others. Asks the system bus; polkit may show its own
/// prompt: a background thread.
pub fn eject(root: &Path) -> Result<(), EjectError> {
    let bus = Connection::system().map_err(|e| eject_error(&e))?;
    let model = model(&objects(&bus).map_err(|e| eject_error(&e))?);
    let plan = if is_ejectable(root) {
        model.plan(root)?
    } else {
        model.unmount_plan(root)?
    };
    for block in &plan.unmount {
        match call(&bus, block, FILESYSTEM, "Unmount") {
            Err(e) if is_not_mounted(&e) => {}
            Err(e) => {
                return Err(match eject_error(&e) {
                    EjectError::Busy => busy_by(
                        model
                            .blocks
                            .iter()
                            .filter(|b| b.path == *block)
                            .flat_map(|b| &b.mounts),
                    ),
                    other => other,
                });
            }
            Ok(()) => {}
        }
    }
    for block in &plan.lock {
        call(&bus, block, ENCRYPTED, "Lock").map_err(|e| eject_error(&e))?;
    }
    let done = match plan.action {
        Action::Eject => call(&bus, &plan.drive, DRIVE, "Eject"),
        Action::PowerOff => call(&bus, &plan.drive, DRIVE, "PowerOff"),
        Action::Nothing => Ok(()),
    };
    done.map_err(|e| eject_error(&e))
}

/// What the disc in the optical drive the folder at `root` is on is; not optical when `root`
/// isn't on a drive UDisks knows. A bus call: background thread.
pub fn disc_media(root: &Path) -> DiscMedia {
    model_now()
        .ok()
        .and_then(|m| m.drive_at(root).map(DriveInfo::media))
        .unwrap_or(DiscMedia::NotOptical)
}

/// The key of the physical drive the folder at `path` is on: UDisks's name for it, so two
/// partitions of one disk share it; the mount's device where UDisks can't say (a logical volume,
/// no UDisks); `None` when `path` is on no mount. A share's key is its address. Asked once for
/// each device. A bus call: background thread.
pub fn drive_key(path: &Path) -> Option<String> {
    static KNOWN: LazyLock<Mutex<HashMap<String, String>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let all = mounts::mounts();
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mount = mounts::mount_of(&all, &real)?;
    if mount.is_network() {
        return Some(format!("net:{}", mount.source));
    }
    let device = format!("{}:{}", mount.source, mount.point.display());
    if let Some(key) = KNOWN.lock().get(&device) {
        return Some(key.clone());
    }
    let named = model_now()
        .ok()
        .and_then(|m| m.drive_at(&mount.point).map(|d| d.id.clone()))
        .filter(|id| !id.is_empty());
    Some(match named {
        Some(id) => {
            let key = format!("disk:{id}");
            KNOWN.lock().insert(device, key.clone());
            key
        }
        None => format!("dev:{}", mount.source),
    })
}

// What `/sys` and the mount table say, for a menu.

/// What the kernel tells of the device behind a mount, without a bus call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Class {
    optical: bool,
    removable: bool,
    /// On the USB bus: an external disk, which doesn't say it is removable.
    usb: bool,
}

fn class_of(mount: &Mount) -> Class {
    let device = std::fs::canonicalize(&mount.source).ok();
    let name = device
        .as_ref()
        .and_then(|d| d.file_name())
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let optical = is_optical_name(&name);
    let usb = std::fs::canonicalize(Path::new("/sys/class/block").join(&name)).is_ok_and(|p| {
        p.components()
            .any(|c| c.as_os_str().as_bytes().starts_with(b"usb"))
    });
    Class {
        optical,
        removable: disks::kind_of_mount(mount).is_some_and(|k| k.removable),
        usb,
    }
}

/// Whether a block device's name (`sr0`, `scd1`) is a CD or DVD drive's.
fn is_optical_name(name: &str) -> bool {
    ["sr", "scd"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The class of the mount at `root`; `None` for a share or a path on no mount.
fn class_at(root: &Path) -> Option<Class> {
    let all = mounts::mounts();
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mount = mounts::mount_of(&all, &real)?;
    (!mount.is_network()).then(|| class_of(mount))
}

/// Whether the folder at `root` is on a drive that can be taken out: a stick or a card (the
/// kernel's removable flag), an external USB disk, or an optical drive. Reads `/sys`, no bus.
pub fn is_ejectable(root: &Path) -> bool {
    class_at(root).is_some_and(|c| c.optical || c.removable || c.usb)
}

/// Whether [`eject`] only unmounts what is mounted at `root`: a disk that stays in the computer,
/// mounted because the user opened it. Reads the mount table and `/sys`, no bus.
pub fn is_unmountable(root: &Path) -> bool {
    mounts::mounts()
        .iter()
        .any(|m| m.point == root && m.is_by_udisks())
        && !is_ejectable(root)
}

/// Whether the folder at `root` is on an optical drive (`/dev/sr0`). No bus, no disc access.
pub fn is_optical(root: &Path) -> bool {
    class_at(root).is_some_and(|c| c.optical)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use zbus::zvariant::{ObjectPath, Value};

    use super::{
        Action, BLOCK, Block, DriveInfo, ENCRYPTED, FILESYSTEM, LOOP, Model, Objects, PARTITION,
        Plan, Volume, is_optical_name,
    };
    use crate::disc::DiscMedia;
    use crate::error::EjectError;

    fn drive(path: &str, id: &str) -> DriveInfo {
        DriveInfo {
            path: path.into(),
            id: id.into(),
            ..DriveInfo::default()
        }
    }

    fn block(path: &str, drive: Option<&str>, mount: Option<&str>) -> Block {
        Block {
            path: path.into(),
            drive: drive.map(Into::into),
            mounts: mount.map(PathBuf::from).into_iter().collect(),
            ..Block::default()
        }
    }

    /// A stick with two partitions (one mounted, one unlocked from encryption), and a disc.
    fn model() -> Model {
        let stick = DriveInfo {
            can_power_off: true,
            ejectable: true,
            ..drive("/d/stick", "Kingston-DT")
        };
        let disc = DriveInfo {
            optical: true,
            media_available: true,
            can_power_off: true,
            ..drive("/d/sr0", "QEMU-DVD")
        };
        let mut crypt = block("/b/sdb2", Some("/d/stick"), None);
        crypt.encrypted = true;
        let mut clear = block("/b/dm0", None, Some("/media/me/secret"));
        clear.backing = Some("/b/sdb2".into());
        Model {
            blocks: vec![
                block("/b/sdb1", Some("/d/stick"), Some("/media/me/STICK")),
                crypt,
                clear,
                block("/b/sr0", Some("/d/sr0"), Some("/media/me/DISC")),
                block("/b/lvm", None, Some("/")),
            ],
            drives: vec![stick, disc],
        }
    }

    #[test]
    fn a_mount_is_found_through_its_block_and_encrypted_device() {
        let m = model();
        let id = |root: &str| m.drive_at(Path::new(root)).map(|d| d.id.as_str());
        assert_eq!(id("/media/me/STICK"), Some("Kingston-DT"));
        // The unlocked volume is on the drive its encrypted device is on.
        assert_eq!(id("/media/me/secret"), Some("Kingston-DT"));
        assert_eq!(id("/media/me/DISC"), Some("QEMU-DVD"));
        assert_eq!(id("/"), None);
        assert_eq!(id("/nowhere"), None);
    }

    #[test]
    fn ejecting_a_stick_unmounts_every_volume_locks_and_powers_off() {
        let plan = model().plan(Path::new("/media/me/STICK")).unwrap();
        let mut unmount = plan.unmount.clone();
        unmount.sort();
        assert_eq!(unmount, ["/b/dm0", "/b/sdb1"]);
        assert_eq!(plan.lock, ["/b/sdb2"]);
        assert_eq!(plan.drive, "/d/stick");
        assert_eq!(plan.action, Action::PowerOff);
    }

    #[test]
    fn a_disc_is_ejected_not_powered_off() {
        let plan = model().plan(Path::new("/media/me/DISC")).unwrap();
        assert_eq!(
            plan,
            Plan {
                unmount: vec!["/b/sr0".into()],
                lock: Vec::new(),
                drive: "/d/sr0".into(),
                action: Action::Eject,
            }
        );
    }

    #[test]
    fn what_is_not_a_known_drive_says_why() {
        let m = model();
        // Mounted, but UDisks has no drive for it (a logical volume).
        assert!(matches!(m.plan(Path::new("/")), Err(EjectError::NotFound)));
        assert!(matches!(
            m.plan(Path::new("/media/me/other")),
            Err(EjectError::NotDrive)
        ));
    }

    #[test]
    fn a_drive_that_cannot_be_ejected_is_only_unmounted() {
        let mut m = model();
        m.drives[0].can_power_off = false;
        m.drives[0].ejectable = false;
        assert_eq!(
            m.plan(Path::new("/media/me/STICK")).unwrap().action,
            Action::Nothing
        );
        m.drives[0].ejectable = true;
        assert_eq!(
            m.plan(Path::new("/media/me/STICK")).unwrap().action,
            Action::Eject
        );
    }

    /// Unmounting a disk that stays in the computer leaves the others on it as they are, and locks
    /// it again if it was unlocked.
    #[test]
    fn unmounting_one_volume_leaves_the_others_of_its_drive() {
        let plan = |root: &str| model().unmount_plan(Path::new(root));
        let only = |block: &str, lock: &[&str]| Plan {
            unmount: vec![block.to_owned()],
            lock: lock.iter().map(|&b| b.to_owned()).collect(),
            drive: String::new(),
            action: Action::Nothing,
        };
        assert_eq!(plan("/media/me/STICK").unwrap(), only("/b/sdb1", &[]));
        assert_eq!(
            plan("/media/me/secret").unwrap(),
            only("/b/dm0", &["/b/sdb2"])
        );
        assert!(matches!(plan("/nowhere"), Err(EjectError::NotDrive)));
    }

    #[test]
    fn a_disc_is_blank_when_udisks_says_so() {
        let mut d = drive("/d/sr0", "x");
        assert_eq!(d.media(), DiscMedia::NotOptical);
        d.optical = true;
        assert_eq!(d.media(), DiscMedia::NoDisc);
        d.media_available = true;
        d.blank = true;
        assert_eq!(d.media(), DiscMedia::Blank);
        d.blank = false;
        assert_eq!(d.media(), DiscMedia::Readable);
    }

    /// A path as UDisks sends one.
    fn bytes(path: &str) -> Value<'static> {
        Value::from([path.as_bytes(), b"\0"].concat())
    }

    /// An interface of a device, with its properties.
    type Interface<'a> = (&'a str, Vec<(&'a str, Value<'a>)>);

    /// What `GetManagedObjects` answers: for each device its properties by interface.
    fn answer(devices: Vec<(&str, Vec<Interface<'_>>)>) -> Objects {
        let owned = |props: Vec<(&str, Value<'_>)>| {
            props
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.try_to_owned().unwrap()))
                .collect()
        };
        devices
            .into_iter()
            .map(|(name, interfaces)| {
                let path = ObjectPath::try_from(format!("/block_devices/{name}")).unwrap();
                let interfaces = interfaces
                    .into_iter()
                    .map(|(interface, props)| (interface.to_owned(), owned(props)))
                    .collect();
                (path.into(), interfaces)
            })
            .collect()
    }

    /// #1702: the volumes listed are those the user can mount: a Windows partition, one `fstab`
    /// has in `/mnt`, an image the user attached. Not what is mounted, the system's own, a pool's
    /// disks, or another user's image.
    #[test]
    #[expect(clippy::too_many_lines, reason = "one table: a device of each kind")]
    fn volumes_that_can_be_mounted_are_listed() {
        let block = |name: &str, usage: &str, kind: &str, uuid: &str, label: &str| {
            vec![
                ("Device", bytes(&format!("/dev/{name}"))),
                ("IdUsage", Value::from(usage.to_owned())),
                ("IdType", Value::from(kind.to_owned())),
                ("IdUUID", Value::from(uuid.to_owned())),
                ("IdLabel", Value::from(label.to_owned())),
                ("Size", Value::from(1_000_u64)),
            ]
        };
        let with = |mut props: Vec<(&'static str, Value<'static>)>, name, value| {
            props.push((name, value));
            props
        };
        let fstab = |dir: &str, opts: &str| {
            let details = std::collections::HashMap::from([
                ("dir".to_owned(), bytes(dir)),
                ("opts".to_owned(), bytes(opts)),
            ]);
            Value::from(vec![("fstab".to_owned(), details)])
        };
        let unmounted = || (FILESYSTEM, Vec::new());
        let at = |point: &str| {
            (
                FILESYSTEM,
                vec![("MountPoints", Value::from(vec![bytes(point)]))],
            )
        };
        let attached = |uid: u32| (LOOP, vec![("SetupByUID", Value::from(uid))]);
        let on = |disk: &str| {
            let disk = ObjectPath::try_from(format!("/block_devices/{disk}")).unwrap();
            (PARTITION, vec![("Table", Value::from(disk))])
        };
        let data = |name: &str, uuid: &str| block(name, "filesystem", "ext4", uuid, "");
        let objects = answer(vec![
            ("root", vec![(BLOCK, data("sda2", "root")), at("/")]),
            (
                "windows",
                vec![
                    (BLOCK, block("sda3", "filesystem", "ntfs", "w", "Windows")),
                    unmounted(),
                ],
            ),
            (
                "efi",
                vec![
                    (BLOCK, with(data("sda1", "e"), "HintIgnore", true.into())),
                    unmounted(),
                ],
            ),
            (
                "swap",
                vec![(BLOCK, block("sda4", "other", "swap", "s", ""))],
            ),
            (
                "pool",
                vec![
                    (
                        BLOCK,
                        block("sda5", "filesystem", "zfs_member", "z", "tank"),
                    ),
                    unmounted(),
                ],
            ),
            // Two disks of one btrfs, mounted; and of another that isn't.
            ("b1", vec![(BLOCK, data("sdb", "raid")), at("/mnt/raid")]),
            ("b2", vec![(BLOCK, data("sdc", "raid")), unmounted()]),
            ("b3", vec![(BLOCK, data("sdd", "other-raid")), unmounted()]),
            ("b4", vec![(BLOCK, data("sde", "other-raid")), unmounted()]),
            (
                "backup",
                vec![
                    (
                        BLOCK,
                        with(
                            data("sdf1", "f"),
                            "Configuration",
                            fstab("/mnt/backup", "noauto,x-gvfs-name=My%20Backup"),
                        ),
                    ),
                    unmounted(),
                ],
            ),
            (
                "boot",
                vec![
                    (
                        BLOCK,
                        with(data("sdf2", "g"), "Configuration", fstab("/boot", "noauto")),
                    ),
                    unmounted(),
                ],
            ),
            // Encrypted: one is locked, one is unlocked and is the volume on it.
            (
                "locked",
                vec![
                    (BLOCK, block("sdg1", "crypto", "crypto_LUKS", "c1", "Safe")),
                    (ENCRYPTED, Vec::new()),
                ],
            ),
            (
                "unlocked",
                vec![
                    (BLOCK, block("sdg2", "crypto", "BitLocker", "c2", "")),
                    (ENCRYPTED, Vec::new()),
                ],
            ),
            (
                "clear",
                vec![
                    (
                        BLOCK,
                        with(data("sdz", "c3"), "CryptoBackingDevice", {
                            let on = ObjectPath::try_from("/block_devices/unlocked").unwrap();
                            Value::from(on)
                        }),
                    ),
                    unmounted(),
                ],
            ),
            (
                "snap",
                vec![(BLOCK, data("loop0", "l0")), unmounted(), attached(0)],
            ),
            (
                "image",
                vec![(BLOCK, block("loop1", "", "", "", "")), attached(1000)],
            ),
            (
                "part",
                vec![(BLOCK, data("loop1p1", "l1")), unmounted(), on("image")],
            ),
            (
                "theirs",
                vec![(BLOCK, block("loop2", "", "", "", "")), attached(1001)],
            ),
            (
                "their_part",
                vec![(BLOCK, data("loop2p1", "l2")), unmounted(), on("theirs")],
            ),
        ]);
        let volume = |device: &str, name: Option<&str>| Volume {
            device: device.into(),
            name: name.map(Into::into),
            size: 1_000,
            locked: device == "/dev/sdg1",
        };
        assert_eq!(
            super::model(&objects).volumes(Path::new("/home/me"), 1000),
            [
                volume("/dev/loop1p1", None),
                volume("/dev/sda3", Some("Windows")),
                volume("/dev/sdd", None),
                volume("/dev/sdf1", Some("My Backup")),
                volume("/dev/sdg1", Some("Safe")),
                volume("/dev/sdz", None),
            ]
        );
    }

    #[test]
    fn only_a_device_file_is_mounted() {
        let mount = |path: &str| super::mount(Path::new(path), &|_, _| panic!("nothing to ask"));
        assert!(mount("/dev/null").is_none(), "no disk");
        assert!(mount("/").is_none(), "a folder");
        assert!(mount("/dev/none-such").is_none());
    }

    /// Closing the question for a password is no failure to tell of.
    #[test]
    fn why_a_volume_was_not_mounted() {
        use arke_core::net::{FailKind, describe};
        let call = zbus::Message::method_call("/", "Mount").unwrap();
        let call = call.build(&()).unwrap();
        let told = |name: &str| {
            let name = format!("org.freedesktop.UDisks2.Error.{name}");
            let error = zbus::Error::MethodError(
                name.try_into().unwrap(),
                Some("wrong fs type".to_owned()),
                call.clone(),
            );
            describe(&super::mount_error(&error), false)
        };
        assert_eq!(told("NotAuthorizedDismissed").1, FailKind::Declined);
        let left = super::mount_error(&super::declined());
        assert_eq!(describe(&left, false).1, FailKind::Declined);
        assert_eq!(
            told("Failed"),
            ("wrong fs type".to_owned(), FailKind::Other)
        );
        let refused = std::io::ErrorKind::PermissionDenied.into();
        assert_eq!(told("NotAuthorized"), describe(&refused, false));
    }

    #[test]
    fn optical_devices_are_told_by_their_names() {
        for (name, optical) in [
            ("sr0", true),
            ("scd1", true),
            ("sda", false),
            ("sr", false),
            ("sri0", false),
            ("", false),
        ] {
            assert_eq!(is_optical_name(name), optical, "{name}");
        }
    }
}
