//! Disks, sticks and cards, through UDisks2 on the system bus.

use std::collections::HashMap;
use std::ffi::{CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustop_common::dialog::files::{bytes_text, places::is_removable};
use zbus::blocking::{Connection, MessageIterator, connection::Builder};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{MatchRule, message::Type};

const NAME: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const SWAP: &str = "org.freedesktop.UDisks2.Swapspace";
const TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";

/// How long UDisks2 may take to say what there is.
const LOOK: Duration = Duration::from_secs(25);
/// How long it may take to do something: a slow stick is written to before it is let go, and a password may be asked for.
const WORK: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    /// UDisks2's object path of the block device.
    pub id: String,
    pub name: String,
    pub device: String,
    /// The first of its mount points.
    pub mount: Option<PathBuf>,
    /// One of them is `/`.
    pub is_root: bool,
    pub size: u64,
    /// Encrypted, and its password is needed first.
    pub locked: bool,
    /// Part of the computer, as opposed to plugged in.
    pub system: bool,
    /// Its drive can eject, and `Act::Eject` has something to do: false if the volume is not mounted and the drive is in use.
    pub ejectable: bool,
    pub can_power_off: bool,
    /// Mounted somewhere else than where a person's volumes go, say. `act` refuses to unmount or eject it, so it gets no ⏏.
    pub in_use_by_system: bool,
    /// UDisks2's object path of the drive it is on.
    pub drive: Option<String>,
}

type Properties = HashMap<String, OwnedValue>;

/// GetManagedObjects' answer: by path, interface, property.
pub type Objects = HashMap<String, HashMap<String, Properties>>;

/// A property that is a text or an object's path; empty if there is none.
fn text<'a>(of: &'a Properties, name: &str) -> &'a str {
    match of.get(name).map(|value| &**value) {
        Some(Value::Str(text)) => text.as_str(),
        Some(Value::ObjectPath(path)) => path.as_str(),
        _ => "",
    }
}

fn flag(of: &Properties, name: &str) -> bool {
    of.get(name).is_some_and(|value| bool::try_from(value) == Ok(true))
}

/// A path as UDisks2 writes it: bytes, with a zero at the end.
fn path(mut bytes: Vec<u8>) -> PathBuf {
    bytes.truncate(bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len()));
    OsString::from_vec(bytes).into()
}

fn property<T: TryFrom<OwnedValue>>(of: &Properties, name: &str) -> Option<T> {
    T::try_from(of.get(name)?.try_clone().ok()?).ok()
}

fn mounts(objects: &Objects, id: &str) -> Vec<PathBuf> {
    let filesystem = objects.get(id).and_then(|object| object.get(FILESYSTEM));
    let points: Option<Vec<Vec<u8>>> = filesystem.and_then(|filesystem| property(filesystem, "MountPoints"));
    points.unwrap_or_default().into_iter().map(path).collect()
}

/// The device with the contents of an encrypted one that is unlocked.
fn cleartext<'a>(objects: &'a Objects, id: &str) -> Option<&'a str> {
    let encrypted = objects.get(id)?.get(ENCRYPTED)?;
    Some(text(encrypted, "CleartextDevice")).filter(|path| path.len() > 1)
}

/// The drive a block device is on; for the contents of an encrypted one, the drive that one is on.
fn drive<'a>(objects: &'a Objects, id: &str) -> Option<&'a str> {
    let block = objects.get(id)?.get(BLOCK)?;
    let backing = objects.get(text(block, "CryptoBackingDevice")).and_then(|object| object.get(BLOCK));
    Some(text(backing.unwrap_or(block), "Drive")).filter(|path| path.len() > 1)
}

/// Where it is mounted other than where a person's volumes go.
fn system_mount(objects: &Objects, id: &str) -> Option<PathBuf> {
    mounts(objects, id).into_iter().find(|at| !is_removable(at))
}

/// Whether the system may be running from it: it is mounted where the system's parts are, swapped to, or a member of an
/// LVM or a RAID, whose own devices name neither it nor its drive; or another device of the same btrfs is so.
fn in_use_by_system(objects: &Objects, id: &str) -> bool {
    let block = |id: &str| objects.get(id).and_then(|object| object.get(BLOCK));
    let used = |id: &str| {
        let member = block(id).is_some_and(|block| text(block, "IdUsage") == "raid" || text(block, "IdType").ends_with("_member"));
        let swap = objects.get(id).and_then(|object| object.get(SWAP)).is_some_and(|swap| flag(swap, "Active"));
        member || swap || system_mount(objects, id).is_some()
    };
    used(id) || same_btrfs(objects, id).any(|other| used(other))
}

/// The other devices of the btrfs that this one is a part of: UDisks2 gives the mount points of all to one of them only.
fn same_btrfs<'a>(objects: &'a Objects, id: &'a str) -> impl Iterator<Item = &'a String> {
    let btrfs = |id: &str| objects.get(id)?.get(BLOCK).filter(|block| text(block, "IdType") == "btrfs").map(|block| text(block, "IdUUID")).filter(|uuid| !uuid.is_empty());
    let own = btrfs(id);
    objects.keys().filter(move |other| own.is_some() && *other != id && btrfs(other) == own)
}

/// Whether the drive is one of several in a device, as a card reader's slots are.
fn has_siblings(objects: &Objects, drive: &str) -> bool {
    let sibling = |path: &str| objects.get(path).and_then(|object| object.get(DRIVE)).map_or("", |drive| text(drive, "SiblingId"));
    let id = sibling(drive);
    !id.is_empty() && objects.keys().any(|other| other != drive && sibling(other) == id)
}

/// What a volume without a name of its own is called.
pub fn unnamed(size: u64) -> String {
    format!("{} volume", bytes_text(size))
}

/// What can be opened, mounted or not, in the order of the devices' names.
pub fn volumes(objects: &Objects) -> Vec<Volume> {
    let can_eject = |volume: &Volume| volume.ejectable && plan(objects, volume, &Act::Eject).is_ok();
    let volume = |(id, object): (&String, &HashMap<String, Properties>)| {
        let block = object.get(BLOCK)?;
        let locked = match text(block, "IdUsage") {
            "filesystem" => false,
            // Unlocked, the device with its contents is shown instead.
            "crypto" if cleartext(objects, id).is_none() => true,
            _ => return None,
        };
        if flag(block, "HintIgnore") || object.contains_key(TABLE) {
            return None;
        }
        let size = property(block, "Size").unwrap_or(0);
        let named = [text(block, "HintName"), text(block, "IdLabel")].into_iter().find(|name| !name.is_empty());
        let drive = drive(objects, id);
        let can = |what| drive.and_then(|drive| objects.get(drive)?.get(DRIVE)).is_some_and(|drive| flag(drive, what));
        let volume = Volume {
            id: id.clone(),
            name: named.map_or_else(|| unnamed(size), str::to_owned),
            device: path(property(block, "Device").unwrap_or_default()).to_string_lossy().into_owned(),
            mount: mounts(objects, id).into_iter().next(),
            is_root: mounts(objects, id).iter().any(|at| at == Path::new("/")),
            size,
            locked,
            system: flag(block, "HintSystem"),
            ejectable: can("Ejectable"),
            can_power_off: can("CanPowerOff"),
            in_use_by_system: in_use_by_system(objects, id),
            drive: drive.map(str::to_owned),
        };
        Some(Volume { ejectable: can_eject(&volume), ..volume })
    };
    let mut found: Vec<_> = objects.iter().filter_map(volume).collect();
    found.sort_by(|a, b| rustop_common::natural(&a.device, &b.device));
    found
}

/// No `Debug`: it can hold a password.
pub enum Act {
    Mount,
    /// Unlocks with this password, and mounts what is in it.
    Unlock(String),
    /// Unmounts and locks everything of the drive, then ejects it and turns it off, as far as it can. Of a drive that can
    /// do neither, or that the system uses a part of, it is only this volume that is unmounted and locked.
    Eject,
}

/// The password is overwritten where it is kept. (The copy in the D-Bus message, and those that egui makes as it is typed, are not.)
impl Drop for Act {
    fn drop(&mut self) {
        if let Act::Unlock(password) = self {
            wipe(password);
        }
    }
}

/// Empties a text and overwrites all the room it ever had, which stays its own.
pub fn wipe(text: &mut String) {
    let mut bytes = std::mem::take(text).into_bytes();
    bytes.clear();
    bytes.resize(bytes.capacity(), 0);
    // Or the writes could be left out, as nobody reads them.
    std::hint::black_box(&mut bytes);
    bytes.clear();
    *text = String::from_utf8(bytes).unwrap_or_default();
}

/// How an `Act` ended.
#[derive(Debug, PartialEq)]
pub enum Done {
    Mounted(PathBuf),
    /// With nothing in it that UDisks2 can mount.
    Unlocked,
    /// The volume alone: its drive may still be in use, and is not to be pulled out for this.
    Unmounted,
    /// The whole drive: safe to remove.
    Ejected,
}

/// An object's path, and the interface and method to call on it.
type Call = (String, &'static str, &'static str);

/// The calls an `Act` makes, in their order; none if it is so already. An error if the system uses the volume.
fn plan(objects: &Objects, volume: &Volume, act: &Act) -> Result<Vec<Call>, String> {
    let id = &volume.id;
    let unmount = |id: &String| vec![(id.clone(), FILESYSTEM, "Unmount"); mounts(objects, id).len()];
    // The volume, and what it is in or what is in it.
    let own = |other: &str| other == id || cleartext(objects, other) == Some(id) || cleartext(objects, id) == Some(other);
    if matches!(act, Act::Eject)
        && let Some(used) = objects.keys().find(|other| own(other) && in_use_by_system(objects, other))
    {
        return Err(match system_mount(objects, used) {
            Some(at) => format!("{} is mounted at {}, outside /run/media, /media and /mnt: unmount it where it was mounted", volume.name, at.display()),
            None => format!("{} is in use by the system", volume.name),
        });
    }
    Ok(match act {
        Act::Mount if mounts(objects, id).is_empty() => vec![(id.clone(), FILESYSTEM, "Mount")],
        Act::Unlock(_) if cleartext(objects, id).is_none() => vec![(id.clone(), ENCRYPTED, "Unlock")],
        Act::Mount | Act::Unlock(_) => vec![],
        Act::Eject => {
            let on_drive = |other: &str| volume.drive.is_some() && drive(objects, other) == volume.drive.as_deref();
            // Of the drive as it is now: `volume.ejectable` says whether there is something to eject.
            let ejectable = volume.drive.as_ref().and_then(|drive| objects.get(drive)?.get(DRIVE)).is_some_and(|drive| flag(drive, "Ejectable"));
            // Turning off one slot of a card reader turns off the reader.
            let power_off = volume.can_power_off && !volume.drive.as_ref().is_some_and(|drive| has_siblings(objects, drive));
            let able = ejectable || power_off;
            // A device can be a part of a btrfs that is mounted by another one: gone, it would be missed there.
            let with_drive = |other: &str| own(other) || on_drive(other);
            let missed = |id: &str, going: &dyn Fn(&str) -> bool| same_btrfs(objects, id).filter(|other| !going(other)).find_map(|other| mounts(objects, other).into_iter().next());
            let whole = able && !objects.keys().any(|other| on_drive(other) && (in_use_by_system(objects, other) || missed(other, &with_drive).is_some()));
            let going: &dyn Fn(&str) -> bool = if whole { &with_drive } else { &own };
            if let Some(at) = objects.keys().filter(|other| own(other)).find_map(|other| missed(other, going)) {
                return Err(format!("{} is a part of the volume mounted at {}: eject that first", volume.name, at.display()));
            }
            let mut blocks: Vec<_> = objects.keys().filter(|other| own(other) || whole && on_drive(other)).collect();
            blocks.sort();
            let mut calls: Vec<_> = blocks.iter().flat_map(|id| unmount(id)).collect();
            calls.extend(blocks.iter().filter(|id| cleartext(objects, id).is_some()).map(|id| (id.to_string(), ENCRYPTED, "Lock")));
            if let Some(drive) = volume.drive.as_ref().filter(|_| whole) {
                calls.extend(ejectable.then(|| (drive.clone(), DRIVE, "Eject")));
                calls.extend(power_off.then(|| (drive.clone(), DRIVE, "PowerOff")));
            }
            if able && !whole && calls.is_empty() {
                return Err(format!("{} cannot be ejected: something else on its drive is in use", volume.name));
            }
            calls
        }
    })
}

/// What an unmount or an eject comes to, by the calls it made.
fn ended(calls: &[Call]) -> Done {
    if calls.iter().any(|(_, interface, _)| *interface == DRIVE) { Done::Ejected } else { Done::Unmounted }
}

fn system(limit: Duration) -> Result<Connection, String> {
    let bus = Builder::system().and_then(|bus| bus.method_timeout(limit).build());
    bus.map_err(|e| format!("no system bus: {e}"))
}

/// UDisks2's own words, without the name of the error.
fn said(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(_, Some(words), _) => words,
        e => e.to_string(),
    }
}

fn objects(bus: &Connection) -> Result<Objects, String> {
    let answer = bus.call_method(Some(NAME), ROOT, Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).map_err(said)?;
    let objects: HashMap<OwnedObjectPath, HashMap<String, Properties>> = answer.body().deserialize().map_err(|e| e.to_string())?;
    Ok(objects.into_iter().map(|(path, object)| (path.to_string(), object)).collect())
}

/// Does it. Blocks, also while polkit asks the person for a password: on a
/// thread of its own.
pub fn act(volume: &Volume, act: Act) -> Result<Done, String> {
    act_on(&system(WORK)?, volume, act)
}

fn act_on(bus: &Connection, volume: &Volume, act: Act) -> Result<Done, String> {
    let before = objects(bus)?;
    if !before.contains_key(&volume.id) {
        return Err(format!("{} is no longer there", volume.name));
    }
    let mut answer = None;
    let mut ejected = false;
    let calls = plan(&before, volume, &act)?;
    for &(ref path, interface, method) in &calls {
        let options = HashMap::<&str, Value>::new();
        let result = match &act {
            Act::Unlock(password) => bus.call_method(Some(NAME), path.as_str(), Some(interface), method, &(password, options)),
            _ => bus.call_method(Some(NAME), path.as_str(), Some(interface), method, &(options,)),
        };
        match result {
            Ok(message) => answer = Some(message),
            // Two mount points can go with one call.
            Err(zbus::Error::MethodError(name, ..)) if method == "Unmount" && name.as_str() == "org.freedesktop.UDisks2.Error.NotMounted" => {}
            // It is out and safe to take, whether or not it can still be turned off.
            Err(_) if method == "PowerOff" && ejected => {}
            Err(e) => return Err(said(e)),
        }
        ejected |= method == "Eject";
    }
    match act {
        Act::Eject => Ok(ended(&calls)),
        Act::Mount => match answer {
            Some(answer) => answer.body().deserialize::<String>().map(|at| Done::Mounted(at.into())).map_err(|e| e.to_string()),
            None => mounts(&before, &volume.id).into_iter().next().map(Done::Mounted).ok_or_else(|| format!("{} is not mounted", volume.name)),
        },
        Act::Unlock(_) => {
            let id = match answer {
                Some(answer) => answer.body().deserialize::<OwnedObjectPath>().map_err(|e| e.to_string())?.to_string(),
                None => cleartext(&before, &volume.id).unwrap_or_default().to_owned(),
            };
            // UDisks2 can answer a moment before it has seen what is in it.
            for _ in 0..30 {
                let now = objects(bus)?;
                if now.get(&id).is_some_and(|object| object.contains_key(FILESYSTEM))
                    && let Some(inside) = volumes(&now).into_iter().find(|volume| volume.id == id)
                {
                    return act_on(bus, &inside, Act::Mount);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(Done::Unlocked)
        }
    }
}

/// The volumes there are now. Blocks.
pub fn snapshot() -> Result<Vec<Volume>, String> {
    objects(&system(LOOK)?).map(|objects| volumes(&objects))
}

/// Calls `changed`, on a thread of its own, once as it begins to listen and then whenever something of UDisks2's changes:
/// several times for one stick, so the caller has to coalesce. Without a system bus never.
pub fn watch(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        if let Ok(bus) = system(LOOK) {
            let _ = watch_on(&bus, changed);
        }
    });
}

fn watch_on(bus: &Connection, changed: impl Fn()) -> zbus::Result<()> {
    let rule = MatchRule::builder().msg_type(Type::Signal).sender(NAME)?.path_namespace(ROOT)?.build();
    let signals = MessageIterator::for_match_rule(rule, bus, None)?;
    // What changed between the caller's first look and now.
    changed();
    for signal in signals.flatten() {
        let header = signal.header();
        if header.member().is_some_and(|member| ["InterfacesAdded", "InterfacesRemoved", "PropertiesChanged"].contains(&member.as_str())) {
            changed();
        }
    }
    Ok(())
}

/// What is mounted, as /proc/self/mountinfo has it: the one place it is read. Lossily, since one mount point that is not
/// text must not empty the table. With `FILE_EXPLORER_MOUNTS` set, the text of the file that names, for testing away from
/// the real volumes and their trashes: `/dev/null` for none. If that can't be read nothing is mounted, never the real table.
pub fn mount_table() -> String {
    table_in(std::env::var_os("FILE_EXPLORER_MOUNTS"))
}

fn table_in(named: Option<OsString>) -> String {
    let file = named.unwrap_or_else(|| "/proc/self/mountinfo".into());
    String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).into_owned()
}

/// The free and the total bytes of the file system a path is on. Blocks.
pub fn free(path: &Path) -> Option<(u64, u64)> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: all zeroes is a valid value of this plain struct.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path ends in a zero, and `stat` is there to be written to.
    let done = unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0;
    done.then_some((stat.f_bavail.saturating_mul(stat.f_frsize), stat.f_blocks.saturating_mul(stat.f_frsize)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::bus::Bus;
    use std::sync::mpsc::channel;
    use zbus::zvariant::ObjectPath;

    #[test]
    fn the_table_of_mounts_is_the_one_that_is_named() {
        let real = table_in(None);
        assert!(real.lines().any(|line| line.split(' ').nth(4) == Some("/")), "{real}");
        let file = std::env::temp_dir().join(format!("file-explorer-mounts-{}", std::process::id()));
        std::fs::write(&file, b"1 0 0:1 / /mnt/\xff rw - ext4 /dev/x rw\n").unwrap();
        assert_eq!(table_in(Some(file.clone().into())), "1 0 0:1 / /mnt/\u{fffd} rw - ext4 /dev/x rw\n");
        std::fs::remove_file(&file).unwrap();
        // Not there any more, no file, or nothing named: empty, and not the real one.
        for none in [file.as_os_str(), "/dev/null".as_ref(), "/".as_ref(), "".as_ref()] {
            assert_eq!(table_in(Some(none.into())), "", "{none:?}");
        }
    }

    const STICK: &str = "/org/freedesktop/UDisks2/drives/Stick";
    const DISK: &str = "/org/freedesktop/UDisks2/drives/Disk";

    fn block(name: &str) -> String {
        format!("{ROOT}/block_devices/{name}")
    }

    fn at(path: &str) -> Value<'static> {
        ObjectPath::try_from(path.to_owned()).unwrap().into()
    }

    fn bytes(text: &str) -> Vec<u8> {
        [text.as_bytes(), b"\0"].concat()
    }

    /// The objects of a test, made as UDisks2 describes them.
    #[derive(Default)]
    struct Made(Objects);

    impl Made {
        fn set(mut self, path: &str, interface: &str, properties: Vec<(&str, Value<'static>)>) -> Made {
            let into = self.0.entry(path.to_owned()).or_default().entry(interface.to_owned()).or_default();
            into.extend(properties.into_iter().map(|(name, value)| (name.to_owned(), value.try_into().unwrap())));
            self
        }

        fn block(self, name: &str, drive: &str, usage: &'static str, label: &'static str) -> Made {
            let device = bytes(&format!("/dev/{name}"));
            let properties = vec![
                ("Device", device.into()),
                ("Drive", at(drive)),
                ("CryptoBackingDevice", at("/")),
                ("IdUsage", usage.into()),
                ("IdLabel", label.into()),
                ("HintName", "".into()),
                ("HintSystem", false.into()),
                ("HintIgnore", false.into()),
                ("Size", 16_008_609_792u64.into()),
            ];
            self.set(&block(name), BLOCK, properties)
        }

        fn filesystem(self, name: &str, mounts: &[&str]) -> Made {
            let mounts: Vec<Vec<u8>> = mounts.iter().map(|at| bytes(at)).collect();
            self.set(&block(name), FILESYSTEM, vec![("MountPoints", mounts.into())])
        }

        fn hint(self, name: &str, hint: &str) -> Made {
            self.set(&block(name), BLOCK, vec![(hint, true.into())])
        }

        fn drive(self, path: &str, ejectable: bool, power: bool) -> Made {
            self.set(path, DRIVE, vec![("Ejectable", ejectable.into()), ("CanPowerOff", power.into())])
        }

        /// An encrypted partition of `drive`; with `inside`, unlocked, and that is the device with its contents.
        fn encrypted(self, name: &str, drive: &str, inside: Option<&str>) -> Made {
            let made = self.block(name, drive, "crypto", "").set(&block(name), ENCRYPTED, vec![("CleartextDevice", at(&inside.map_or("/".into(), block)))]);
            let Some(inside) = inside else { return made };
            made.block(inside, "/", "filesystem", "Secret").set(&block(inside), BLOCK, vec![("CryptoBackingDevice", at(&block(name)))])
        }

        fn only(&self) -> Volume {
            let mut found = volumes(&self.0);
            assert_eq!(found.len(), 1, "{found:?}");
            found.remove(0)
        }

        fn volume(&self, name: &str) -> Volume {
            volumes(&self.0).into_iter().find(|volume| volume.id == block(name)).unwrap()
        }

        /// The calls, as "device method".
        fn plan(&self, name: &str, act: Act) -> Vec<String> {
            let volume = self.volume(name);
            let last = |path: &str| path.rsplit(['/', '.']).next().unwrap().to_owned();
            plan(&self.0, &volume, &act).unwrap().iter().map(|(path, interface, method)| format!("{} {}.{method}", last(path), last(interface))).collect()
        }
    }

    #[test]
    fn a_password_is_overwritten_where_it_was() {
        let mut text = String::with_capacity(64);
        text.push_str("hunter2 and more");
        text.truncate(7); // typed, and some taken back: that is still there
        let (at, room) = (text.as_ptr(), text.capacity());
        wipe(&mut text);
        assert!(text.is_empty() && text.as_ptr() == at && text.capacity() == room);
        // SAFETY: all of its room was written, and is still the text's.
        assert!(unsafe { std::slice::from_raw_parts(at, room) }.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_mounted_partition() {
        let made = Made::default().drive(DISK, false, false).block("sda1", DISK, "filesystem", "").filesystem("sda1", &["/", "/home"]).hint("sda1", "HintSystem");
        let expected = Volume {
            id: block("sda1"),
            name: "16.0 GB volume".into(),
            device: "/dev/sda1".into(),
            mount: Some("/".into()),
            is_root: true,
            size: 16_008_609_792,
            locked: false,
            system: true,
            ejectable: false,
            can_power_off: false,
            in_use_by_system: true,
            drive: Some(DISK.into()),
        };
        assert_eq!(made.only(), expected);
    }

    #[test]
    fn an_unmounted_stick() {
        let made = Made::default().drive(STICK, true, true).block("sdb1", STICK, "filesystem", "HOLIDAY").filesystem("sdb1", &[]);
        let stick = made.only();
        assert_eq!((stick.name.as_str(), stick.mount, stick.system), ("HOLIDAY", None, false));
        // The name the system's settings give it goes before its label.
        assert_eq!(made.set(&block("sdb1"), BLOCK, vec![("HintName", "Photos".into())]).only().name, "Photos");
    }

    #[test]
    fn no_label_is_named_by_size() {
        assert_eq!(Made::default().block("sdb1", "/", "filesystem", "").only().name, "16.0 GB volume");
    }

    #[test]
    fn ignored_and_non_filesystems_are_left_out() {
        let made = Made::default()
            .block("zram0", "/", "other", "zram0")
            .block("sda1", DISK, "filesystem", "EFI")
            .hint("sda1", "HintIgnore")
            .block("sda", DISK, "", "")
            .set(&block("sda"), TABLE, vec![])
            // An installer's stick: a file system on the whole device, and a partition table as well.
            .block("sdb", STICK, "filesystem", "ARCH")
            .set(&block("sdb"), TABLE, vec![])
            .block("sr0", DISK, "", "")
            .drive(DISK, false, false)
            .set(&format!("{ROOT}/Manager"), "org.freedesktop.UDisks2.Manager", vec![]);
        assert_eq!(volumes(&made.0), []);
        assert_eq!(volumes(&Objects::new()), []);
    }

    #[test]
    fn a_locked_volume() {
        let volume = Made::default().encrypted("sdb1", STICK, None).only();
        assert_eq!((volume.id, volume.locked, volume.mount), (block("sdb1"), true, None));
    }

    #[test]
    fn an_unlocked_one_shows_its_cleartext_device() {
        let made = Made::default().drive(STICK, true, true).encrypted("sdb1", STICK, Some("dm_2d1")).filesystem("dm_2d1", &["/run/media/m/Secret"]);
        let volume = made.only();
        assert_eq!((volume.id.as_str(), volume.name.as_str(), volume.locked), (block("dm_2d1").as_str(), "Secret", false));
        assert_eq!(volume.mount, Some("/run/media/m/Secret".into()));
        // It names no drive itself.
        assert_eq!((volume.drive.as_deref(), volume.ejectable, volume.can_power_off), (Some(STICK), true, true));
    }

    #[test]
    fn the_drive_decides_eject_and_power_off() {
        for (ejectable, power) in [(false, false), (true, false), (false, true), (true, true)] {
            let volume = Made::default().drive(STICK, ejectable, power).block("sdb1", STICK, "filesystem", "").only();
            assert_eq!((volume.ejectable, volume.can_power_off), (ejectable, power));
        }
        let volume = Made::default().block("loop0", "/", "filesystem", "").only();
        assert_eq!((volume.ejectable, volume.can_power_off, volume.drive), (false, false, None));
    }

    #[test]
    fn device_names_drop_the_zero_byte() {
        let made = Made::default().block("sdb10", "/", "filesystem", "").block("sdb2", "/", "filesystem", "").filesystem("sdb2", &["/run/media/m/a b"]);
        let found = volumes(&made.0);
        assert_eq!(found.iter().map(|volume| volume.device.as_str()).collect::<Vec<_>>(), ["/dev/sdb2", "/dev/sdb10"]);
        assert_eq!(found[0].mount, Some("/run/media/m/a b".into()));
    }

    #[test]
    fn mounting_and_unlocking_what_is_so_already_calls_nothing() {
        let made = Made::default().block("sdb1", "/", "filesystem", "").filesystem("sdb1", &[]).encrypted("sdb2", "/", None);
        assert_eq!(made.plan("sdb1", Act::Mount), ["sdb1 Filesystem.Mount"]);
        assert_eq!(made.plan("sdb2", Act::Unlock("secret".into())), ["sdb2 Encrypted.Unlock"]);
        let volume = volumes(&made.0).into_iter().find(|volume| volume.locked).unwrap();
        let made = made.filesystem("sdb1", &["/mnt/a", "/mnt/b"]).encrypted("sdb2", "/", Some("dm_2d1"));
        assert!(made.plan("sdb1", Act::Mount).is_empty());
        assert_eq!(made.plan("sdb1", Act::Eject), ["sdb1 Filesystem.Unmount"; 2]);
        assert_eq!(plan(&made.0, &volume, &Act::Unlock("secret".into())), Ok(vec![]));
    }

    #[test]
    fn eject_empties_the_whole_drive_first() {
        let made = Made::default()
            .drive(STICK, true, true)
            .block("sdb", STICK, "", "")
            .set(&block("sdb"), TABLE, vec![])
            .block("sdb1", STICK, "filesystem", "")
            .filesystem("sdb1", &["/run/media/m/a"])
            .encrypted("sdb2", STICK, Some("dm_2d1"))
            .filesystem("dm_2d1", &["/run/media/m/Secret"])
            .block("sdc1", DISK, "filesystem", "")
            .filesystem("sdc1", &["/mnt/other"]);
        let calls = ["dm_2d1 Filesystem.Unmount", "sdb1 Filesystem.Unmount", "sdb2 Encrypted.Lock", "Stick Drive.Eject", "Stick Drive.PowerOff"];
        assert_eq!(made.plan("sdb1", Act::Eject), calls);
        assert_eq!(made.plan("dm_2d1", Act::Eject), calls);
        assert_eq!(made.drive(STICK, false, true).plan("sdb1", Act::Eject), [calls[0], calls[1], calls[2], calls[4]]);
    }

    #[test]
    fn eject_leaves_the_rest_of_a_fixed_drive_and_of_the_systems_alone() {
        // A drive that stays where it is; and one that could go, but that the system runs from.
        for (removable, root) in [(false, "/mnt/games"), (true, "/")] {
            let made = Made::default()
                .drive(DISK, removable, removable)
                .block("sda1", DISK, "filesystem", "")
                .filesystem("sda1", &[root])
                .block("sda2", DISK, "filesystem", "")
                .filesystem("sda2", &["/mnt/data"])
                .encrypted("sda3", DISK, Some("dm_2d1"))
                .filesystem("dm_2d1", &["/mnt/secret"]);
            assert_eq!(made.plan("sda2", Act::Eject), ["sda2 Filesystem.Unmount"]);
            assert_eq!(made.plan("dm_2d1", Act::Eject), ["dm_2d1 Filesystem.Unmount", "sda3 Encrypted.Lock"]);
        }
        let made = Made::default().block("loop0", "/", "filesystem", "").filesystem("loop0", &["/mnt/iso"]);
        assert_eq!(made.plan("loop0", Act::Eject), ["loop0 Filesystem.Unmount"]);
    }

    #[test]
    fn what_the_system_uses_is_neither_unmounted_nor_ejected() {
        // As on a computer with everything on one btrfs, encrypted; also if the drive could be ejected.
        for removable in [false, true] {
            let made = Made::default().drive(DISK, removable, removable).encrypted("sdb2", DISK, None);
            let before = made.volume("sdb2");
            let made = made.encrypted("sdb2", DISK, Some("dm_2d0")).filesystem("dm_2d0", &["/", "/home", "/root", "/srv", "/var/cache", "/var/log", "/var/tmp"]);
            let root = made.volume("dm_2d0");
            assert!(root.in_use_by_system);
            // The second is what a window has that has not heard yet that it was unlocked.
            for volume in [root, before] {
                assert!(plan(&made.0, &volume, &Act::Eject).unwrap_err().contains("mounted at /, outside"));
            }
        }
        // One such mount point among others is enough.
        let made = Made::default().block("sda1", DISK, "filesystem", "Data").filesystem("sda1", &["/mnt/data", "/srv"]);
        assert!(made.volume("sda1").in_use_by_system && plan(&made.0, &made.volume("sda1"), &Act::Eject).is_err());
        let made = made.filesystem("sda1", &["/mnt/data", "/run/media/m/Data"]);
        assert!(!made.volume("sda1").in_use_by_system);
        assert_eq!(made.plan("sda1", Act::Eject).len(), 2);
    }

    #[test]
    fn a_drive_the_system_has_a_part_of_is_not_taken_whole() {
        let stick = || Made::default().drive(STICK, true, true).block("sdb2", STICK, "filesystem", "").filesystem("sdb2", &["/run/media/m/Data"]).block("sdb1", STICK, "filesystem", "");
        let alone = ["sdb2 Filesystem.Unmount"];
        for mount in ["/", "/boot", "/home", "/usr"] {
            assert_eq!(stick().filesystem("sdb1", &[mount]).plan("sdb2", Act::Eject), alone, "{mount}");
        }
        // What is on LVM or a RAID names no drive, so its members have to do; also one that is encrypted.
        let kind = |made: Made, name: &str, usage: &'static str, kind: &'static str| made.set(&block(name), BLOCK, vec![("IdUsage", usage.into()), ("IdType", kind.into())]);
        for (usage, member) in [("raid", "LVM2_member"), ("raid", "linux_raid_member"), ("filesystem", "zfs_member")] {
            assert_eq!(kind(stick(), "sdb1", usage, member).plan("sdb2", Act::Eject), alone, "{member}");
            assert_eq!(kind(stick().encrypted("sdb3", STICK, Some("dm_2d1")), "dm_2d1", usage, member).plan("sdb2", Act::Eject), alone, "{member}, encrypted");
        }
        assert_eq!(stick().plan("sdb2", Act::Eject).len(), 3);
    }

    fn kind(made: Made, name: &str, kind: &'static str, uuid: &'static str) -> Made {
        made.set(&block(name), BLOCK, vec![("IdType", kind.into()), ("IdUUID", uuid.into())])
    }

    #[test]
    fn a_drive_the_system_swaps_to_is_not_taken_whole() {
        for (active, last) in [(true, "sdb1 Filesystem.Unmount"), (false, "Stick Drive.PowerOff")] {
            let made = Made::default().drive(STICK, true, true).block("sdb1", STICK, "filesystem", "").filesystem("sdb1", &["/run/media/m/a"]);
            let plain = made.block("sdb2", STICK, "other", "").set(&block("sdb2"), SWAP, vec![("Active", active.into())]);
            assert_eq!(plain.plan("sdb1", Act::Eject).last().unwrap(), last);
            // Encrypted, as an installer sets it up.
            let made = plain.set(&block("sdb2"), SWAP, vec![("Active", false.into())]).encrypted("sdb3", STICK, Some("dm_2d1"));
            let made = made.block("dm_2d1", "/", "other", "").set(&block("dm_2d1"), BLOCK, vec![("CryptoBackingDevice", at(&block("sdb3")))]);
            assert_eq!(made.set(&block("dm_2d1"), SWAP, vec![("Active", active.into())]).plan("sdb1", Act::Eject).last().unwrap(), last);
        }
    }

    #[test]
    fn the_other_device_of_a_btrfs_in_use_is_in_use() {
        // UDisks2 has the mount points at one of them only.
        let made = |mount: &str, uuid: &'static str| {
            let made = Made::default().drive(STICK, true, true).block("sda1", DISK, "filesystem", "").filesystem("sda1", &[mount]).block("sdb1", STICK, "filesystem", "").filesystem("sdb1", &[]);
            kind(kind(made, "sda1", "btrfs", uuid), "sdb1", "btrfs", "one")
        };
        let used = made("/", "one");
        let member = used.volume("sdb1");
        assert!(member.in_use_by_system && !member.ejectable);
        assert!(plan(&used.0, &member, &Act::Eject).unwrap_err().contains("in use by the system"));
        for free in [made("/", "two"), kind(kind(made("/", ""), "sdb1", "btrfs", ""), "sda1", "btrfs", ""), kind(kind(made("/", "one"), "sdb1", "vfat", "one"), "sda1", "vfat", "one")] {
            assert!(!free.volume("sdb1").in_use_by_system && free.volume("sdb1").ejectable);
        }
    }

    #[test]
    fn a_stick_of_a_btrfs_that_is_mounted_is_not_said_to_be_safe() {
        // Over two sticks, and mounted: UDisks2 has the mount point at one of them only.
        let sticks = |mounts: &[&str]| {
            let made = Made::default().drive(STICK, true, true).drive(DISK, true, true);
            let made = made.block("sda1", DISK, "filesystem", "Data").filesystem("sda1", mounts).block("sdb1", STICK, "filesystem", "Data").filesystem("sdb1", &[]);
            kind(kind(made, "sda1", "btrfs", "one"), "sdb1", "btrfs", "one")
        };
        let made = sticks(&["/run/media/m/Data"]);
        let other = made.volume("sdb1");
        assert!(!other.ejectable && !other.in_use_by_system);
        let why = "Data is a part of the volume mounted at /run/media/m/Data: eject that first";
        assert_eq!(plan(&made.0, &other, &Act::Eject), Err(why.into()));
        // As a window has it that has not heard yet of the mount.
        assert_eq!(plan(&made.0, &sticks(&[]).volume("sdb1"), &Act::Eject), Err(why.into()));
        // The one that has the mount point unmounts all of it first; and then the other one can go too.
        assert_eq!(made.plan("sda1", Act::Eject), ["sda1 Filesystem.Unmount", "Disk Drive.Eject", "Disk Drive.PowerOff"]);
        assert_eq!(sticks(&[]).plan("sdb1", Act::Eject), ["Stick Drive.Eject", "Stick Drive.PowerOff"]);
        // Encrypted, it is what is in it that is the btrfs's.
        let locked = made.encrypted("sdb2", STICK, Some("dm_2d1")).filesystem("dm_2d1", &[]);
        let locked = kind(locked, "dm_2d1", "btrfs", "one");
        assert_eq!(plan(&locked.0, &locked.volume("dm_2d1"), &Act::Eject), Err("Secret is a part of the volume mounted at /run/media/m/Data: eject that first".into()));
        // A part of the same stick that has nothing to do with it is let go of alone, and nothing is said of the stick.
        let beside = sticks(&["/run/media/m/Data"]).block("sdb3", STICK, "filesystem", "Photos").filesystem("sdb3", &["/run/media/m/Photos"]);
        assert_eq!(beside.plan("sdb3", Act::Eject), ["sdb3 Filesystem.Unmount"]);
        // Both parts on one stick: that is emptied, and goes.
        let one = Made::default().drive(STICK, true, true).block("sdb1", STICK, "filesystem", "").filesystem("sdb1", &["/run/media/m/a"]).block("sdb2", STICK, "filesystem", "").filesystem("sdb2", &[]);
        let one = kind(kind(one, "sdb1", "btrfs", "one"), "sdb2", "btrfs", "one");
        assert_eq!(one.plan("sdb2", Act::Eject), ["sdb1 Filesystem.Unmount", "Stick Drive.Eject", "Stick Drive.PowerOff"]);
    }

    #[test]
    fn only_what_can_be_ejected_says_so() {
        // The system is on the stick's other partition.
        let made = || Made::default().drive(STICK, true, true).block("sdb1", STICK, "filesystem", "").filesystem("sdb1", &["/"]).block("sdb2", STICK, "filesystem", "").filesystem("sdb2", &[]);
        let idle = made();
        assert!(!idle.volume("sdb1").ejectable && !idle.volume("sdb2").ejectable);
        assert!(plan(&idle.0, &idle.volume("sdb2"), &Act::Eject).unwrap_err().contains("drive"));
        // One that is mounted can be let go of, and no more than that is claimed.
        let mounted = made().filesystem("sdb2", &["/run/media/m/a"]);
        assert!(mounted.volume("sdb2").ejectable);
        assert_eq!(ended(&plan(&mounted.0, &mounted.volume("sdb2"), &Act::Eject).unwrap()), Done::Unmounted);
        // Unlocked and not mounted, it can still be locked.
        let unlocked = made().encrypted("sdb3", STICK, Some("dm_2d1")).filesystem("dm_2d1", &[]);
        assert!(unlocked.volume("dm_2d1").ejectable);
        assert_eq!(unlocked.plan("dm_2d1", Act::Eject), ["sdb3 Encrypted.Lock"]);
        // Without the system on it, the whole stick goes, mounted or not.
        for mounts in [&[][..], &["/run/media/m/a"]] {
            let free = made().filesystem("sdb1", &[]).filesystem("sdb2", mounts);
            assert!(free.volume("sdb2").ejectable);
            assert_eq!(ended(&plan(&free.0, &free.volume("sdb2"), &Act::Eject).unwrap()), Done::Ejected);
        }
    }

    #[test]
    fn a_volume_mounted_elsewhere_says_where() {
        for mount in ["/srv/data", "/home/m/disk", "/mnt"] {
            let made = Made::default().block("sdb1", "/", "filesystem", "Data").filesystem("sdb1", &[mount]);
            let expected = format!("Data is mounted at {mount}, outside /run/media, /media and /mnt: unmount it where it was mounted");
            assert_eq!(plan(&made.0, &made.volume("sdb1"), &Act::Eject), Err(expected));
        }
    }

    #[test]
    fn a_card_readers_other_slots_keep_their_power() {
        let last = |one: &'static str, other: &'static str| {
            let made = Made::default().drive(STICK, true, true).drive(DISK, true, true).block("sdb1", STICK, "filesystem", "").filesystem("sdb1", &["/run/media/m/a"]);
            let made = made.set(STICK, DRIVE, vec![("SiblingId", one.into())]).set(DISK, DRIVE, vec![("SiblingId", other.into())]);
            made.plan("sdb1", Act::Eject).pop().unwrap()
        };
        assert_eq!(last("reader", "reader"), "Stick Drive.Eject");
        assert_eq!(last("reader", "another"), "Stick Drive.PowerOff");
        // Drives that say nothing of it are not each other's.
        assert_eq!(last("", ""), "Stick Drive.PowerOff");
    }

    /// Nothing is asked of the real UDisks2: one that only signals stands in for it, on a private bus.
    #[test]
    fn a_change_is_reported() {
        let bus = Bus::new();
        let udisks = bus.connect();
        udisks.request_name(NAME).unwrap();
        let (listening, (told, changes)) = (bus.connect(), channel());
        std::thread::spawn(move || watch_on(&listening, move || told.send(()).unwrap()));
        let next = || changes.recv_timeout(Duration::from_secs(5)).expect("a report");
        next();
        let manager = "org.freedesktop.DBus.ObjectManager";
        udisks.emit_signal(None::<&str>, ROOT, manager, "InterfacesAdded", &()).unwrap();
        next();
        udisks.emit_signal(None::<&str>, format!("{ROOT}/jobs/1"), "org.freedesktop.UDisks2.Job", "Completed", &()).unwrap();
        udisks.emit_signal(None::<&str>, ROOT, manager, "InterfacesRemoved", &()).unwrap();
        next();
        udisks.emit_signal(None::<&str>, block("sdb1"), "org.freedesktop.DBus.Properties", "PropertiesChanged", &()).unwrap();
        next();
        assert!(changes.recv_timeout(Duration::from_millis(100)).is_err());
    }

    /// Only reads. `cargo test -p file-explorer real_volumes -- --ignored --nocapture`
    #[test]
    #[ignore = "asks the real UDisks2"]
    fn real_volumes() {
        snapshot().unwrap().iter().for_each(|volume| println!("{volume:#?}"));
    }

    #[test]
    fn free_and_total_bytes() {
        let (free, total) = super::free(&std::env::temp_dir()).unwrap();
        assert!(free <= total && total > 0);
        assert_eq!(super::free(Path::new("/nowhere/at all")), None);
    }
}
