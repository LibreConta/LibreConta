//! Finds SAGA C on this computer: by its folder, up to two folders deep on every drive, and by
//! the shortcuts of the desktop and of the Start menu, which know it wherever it is.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A drive that does not answer, as one of a network that is off, must not hold up the screen.
const WAIT: Duration = Duration::from_secs(3);
/// How many folders are looked into on one drive.
const FOLDERS: usize = 4000;
/// Large folders of the system, where nobody keeps books.
const NOT_THERE: [&str; 7] = [
    "WINDOWS",
    "PROGRAMDATA",
    "$RECYCLE.BIN",
    "SYSTEM VOLUME INFORMATION",
    "RECOVERY",
    "WINDOWS.OLD",
    "APPDATA",
];

/// The folder has the list of the companies.
pub(crate) fn is_saga(folder: &Path) -> bool {
    folder.join("config.fdb").is_file()
}

fn look(folder: &Path, deep: u8, seen: &mut usize, found: &mut dyn FnMut(PathBuf)) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        *seen += 1;
        if *seen > FOLDERS {
            return;
        }
        let name = entry.file_name().to_string_lossy().to_uppercase();
        if NOT_THERE.contains(&name.as_str()) {
            continue;
        }
        let path = entry.path();
        if is_saga(&path) {
            found(path);
        } else if deep > 0 {
            look(&path, deep - 1, seen, found);
        }
    }
}

/// The file that a shortcut of Windows opens.
fn target(shortcut: &[u8]) -> Option<PathBuf> {
    let number = |at: usize| -> Option<usize> {
        let bytes = shortcut.get(at..at + 4)?;
        usize::try_from(u32::from_le_bytes(bytes.try_into().ok()?)).ok()
    };
    if number(0)? != 0x4c {
        return None;
    }
    let flags = number(0x14)?;
    let mut at = 0x4c;
    if flags & 1 != 0 {
        let size = shortcut.get(at..at + 2)?;
        at += 2 + usize::from(u16::from_le_bytes(size.try_into().ok()?));
    }
    // Without the second flag, or without a local path, it leads elsewhere.
    if flags & 2 == 0 || number(at + 8)? & 1 == 0 {
        return None;
    }
    let text = if number(at + 4)? >= 0x24 {
        let start = at + number(at + 0x1c)?;
        let units: Vec<u16> = shortcut
            .get(start..)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16(&units).ok()?
    } else {
        let start = at + number(at + 0x10)?;
        let bytes = shortcut.get(start..)?;
        let end = bytes.iter().position(|b| *b == 0)?;
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    };
    Some(PathBuf::from(text))
}

fn shortcuts(folder: &Path, deep: u8, found: &mut dyn FnMut(PathBuf)) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_uppercase();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if deep > 0 {
                shortcuts(&path, deep - 1, found);
            }
        } else if name.contains("SAGA") && name.ends_with(".LNK") {
            let program = fs::read(&path).ok().and_then(|bytes| target(&bytes));
            if let Some(folder) = program.as_deref().and_then(Path::parent)
                && is_saga(folder)
            {
                found(folder.to_owned());
            }
        }
    }
}

/// The drives, or the one of Wine.
pub(crate) fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        (b'C'..=b'Z')
            .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
            .collect()
    } else {
        std::env::var_os("HOME")
            .map(|home| Path::new(&home).join(".wine/drive_c"))
            .into_iter()
            .collect()
    }
}

/// Where the choice of a folder starts.
pub(crate) fn tops() -> Vec<PathBuf> {
    let mut tops = drives();
    if !cfg!(windows) {
        tops.extend(std::env::var_os("HOME").map(PathBuf::from));
        tops.push(PathBuf::from("/"));
    }
    tops
}

/// The folders of SAGA C, the newest version first.
pub(crate) fn find() -> Vec<PathBuf> {
    let (sender, receiver) = mpsc::channel();
    for drive in drives() {
        let sender = sender.clone();
        std::thread::spawn(move || {
            look(&drive, 2, &mut 0, &mut |folder| {
                let _ = sender.send(folder);
            });
        });
    }
    let menus = [
        ("APPDATA", "Microsoft\\Windows\\Start Menu\\Programs"),
        ("ProgramData", "Microsoft\\Windows\\Start Menu\\Programs"),
        ("USERPROFILE", "Desktop"),
        ("USERPROFILE", "OneDrive\\Desktop"),
        ("PUBLIC", "Desktop"),
    ];
    std::thread::spawn(move || {
        for (variable, folder) in menus {
            if let Some(start) = std::env::var_os(variable) {
                shortcuts(&Path::new(&start).join(folder), 2, &mut |folder| {
                    let _ = sender.send(folder);
                });
            }
        }
    });
    let started = Instant::now();
    let mut found = BTreeSet::new();
    while let Some(left) = WAIT.checked_sub(started.elapsed()) {
        match receiver.recv_timeout(left) {
            Ok(folder) => {
                found.insert(folder);
            }
            Err(_) => break,
        }
    }
    let mut found: Vec<PathBuf> = found.into_iter().collect();
    found.sort_by(|a, b| b.file_name().cmp(&a.file_name()).then_with(|| a.cmp(b)));
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_found_two_folders_deep_and_not_deeper() {
        let drive = tempfile::tempdir().unwrap();
        let near = drive.path().join("Programe/Conta/SAGA C.3.0");
        let far = drive.path().join("a/b/c/SAGA C.3.0");
        let system = drive.path().join("Windows/SAGA C.3.0");
        for folder in [&near, &far, &system] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("config.fdb"), "").unwrap();
        }
        let mut found = Vec::new();
        look(drive.path(), 2, &mut 0, &mut |folder| found.push(folder));
        assert_eq!(found, [near]);
    }

    /// The parts of a shortcut that are read here, as the format of Windows lays them out.
    fn shortcut(path: &str, unicode: bool) -> Vec<u8> {
        let mut bytes = vec![0_u8; 0x4c];
        bytes[0] = 0x4c;
        bytes[0x14] = 3;
        bytes.extend([3, 0, 9, 9, 9]);
        let header: u32 = if unicode { 0x24 } else { 0x1c };
        let mut info = vec![0_u8; usize::try_from(header).unwrap()];
        info[4..8].copy_from_slice(&header.to_le_bytes());
        info[8] = 1;
        let place = if unicode { 0x1c } else { 0x10 };
        info[place..place + 4].copy_from_slice(&header.to_le_bytes());
        if unicode {
            info.extend(path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        } else {
            info.extend(path.bytes().chain([0]));
        }
        bytes.extend(info);
        bytes
    }

    #[test]
    fn a_shortcut_says_where_the_program_is() {
        let path = "D:\\Programe\\SAGA C.3.0\\sc.exe";
        assert_eq!(target(&shortcut(path, true)).unwrap(), Path::new(path));
        assert_eq!(target(&shortcut(path, false)).unwrap(), Path::new(path));
        let mut elsewhere = shortcut(path, true);
        elsewhere[0x14] = 1;
        assert!(target(&elsewhere).is_none());
        assert!(target(b"not a shortcut").is_none());
        assert!(target(&shortcut(path, true)[..0x60]).is_none());
    }

    #[test]
    fn a_shortcut_on_the_desktop_leads_to_the_folder() {
        let disk = tempfile::tempdir().unwrap();
        let saga = disk.path().join("conta/saga");
        fs::create_dir_all(&saga).unwrap();
        fs::write(saga.join("config.fdb"), "").unwrap();
        let desktop = disk.path().join("Desktop");
        fs::create_dir(&desktop).unwrap();
        let program = saga.join("sc.exe");
        let bytes = shortcut(program.to_str().unwrap(), true);
        fs::write(desktop.join("Saga C.lnk"), bytes).unwrap();
        let mut found = Vec::new();
        shortcuts(&desktop, 1, &mut |folder| found.push(folder));
        assert_eq!(found, [saga]);
    }
}
