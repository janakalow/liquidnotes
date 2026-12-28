//! Writing files so that a crash, a full disk or a power cut leaves either the
//! old file or the new one, never a mixture.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::Duration,
};

/// Replace a file, or make a new one. The new contents are written beside it,
/// put safely on the disk and read back before they take its place.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let fill = |f: &mut File| f.write_all(bytes);
    write_with(path, fill, |tmp| Ok(fs::read(tmp)? == bytes))
}

/// The same for contents that are made as they are written. `sound` checks
/// the new file before it is used.
pub fn write_with(
    path: &Path,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    sound: impl FnOnce(&Path) -> io::Result<bool>,
) -> io::Result<()> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut tmp: OsString = path.as_os_str().to_owned();
    tmp.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Relaxed)));
    let tmp = Path::new(&tmp);
    let new = || {
        let mut f = File::create(tmp)?;
        fill(&mut f)?;
        sync(&f)?;
        drop(f);
        if !sound(tmp)? {
            return Err(io::Error::other("the disk did not keep what was written"));
        }
        replace(tmp, path)
    };
    let done = new();
    if done.is_err() {
        let _ = fs::remove_file(tmp);
    }
    done
}

/// Put what was written safely on the disk.
pub fn sync(f: &File) -> io::Result<()> {
    match f.sync_all() {
        // Some network drives cannot promise this, but can still be used.
        Err(e) if matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput) => {
            Ok(())
        }
        r => r,
    }
}

/// Virus scanners and OneDrive can hold a file for a moment, so try for a while.
fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
    let mut wait = Duration::from_millis(20);
    loop {
        match fs::rename(tmp, path) {
            Err(e) if cfg!(windows) && wait < Duration::from_millis(700) => {
                if e.kind() == io::ErrorKind::NotFound {
                    return Err(e);
                }
                std::thread::sleep(wait);
                wait *= 2;
            }
            r => {
                r?;
                break;
            }
        }
    }
    // Make the new name itself last through a power cut, where that is separate.
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// A number that differs when the contents do (FNV-1a). It must stay the same
/// between versions of the app, because it is stored.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_fails_leaves_the_old_file_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("liquidnote-disk-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a");
        write(&file, b"old").unwrap();
        write(&file, b"new").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        // A folder in the way cannot be replaced by a file.
        let blocked = dir.join("b");
        fs::create_dir_all(blocked.join("c")).unwrap();
        assert!(write(&blocked, b"x").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no temporary files stay");
        fs::remove_dir_all(&dir).unwrap();
    }
}
