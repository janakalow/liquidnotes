//! Safety copies of unsaved work, for when the app or the computer stops.
//!
//! Each copy has a lock file held by the app that made it. The system lets go
//! of the lock however the app ends, so a copy without a held lock was left
//! behind.

use crate::{
    store::{self, Origin},
    Project,
};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Copy {
    path: PathBuf,
    lock: File,
}

fn lock_path(copy: &Path) -> PathBuf {
    copy.with_extension("lock")
}

impl Copy {
    /// A place for a new copy. Nothing is in it until `write`.
    pub fn new(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let name = format!("{}-{}", now.as_millis(), std::process::id());
        Self::take(folder.join(name).with_extension(store::EXTENSION))
    }

    /// Take over a copy that was left behind.
    pub fn take(path: PathBuf) -> io::Result<Self> {
        let lock = File::create(lock_path(&path))?;
        lock.try_lock()?;
        Ok(Self { path, lock })
    }

    /// `origin` is the project's own file, if it has one.
    pub fn write(&self, project: &Project, origin: Option<Origin>) -> io::Result<()> {
        store::save_from(project, &self.path, origin).map(|_| ())
    }

    /// The work is safe elsewhere, or not wanted.
    pub fn discard(self) {
        let _ = fs::remove_file(&self.path);
        drop(self.lock);
        let _ = fs::remove_file(lock_path(&self.path));
    }
}

/// Copies that no running app is using, newest first.
pub fn left_behind(folder: &Path) -> Vec<PathBuf> {
    let Ok(files) = fs::read_dir(folder) else { return vec![] };
    let mut all: Vec<PathBuf> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == store::EXTENSION))
        .filter(|p| {
            let lock = File::options().write(true).open(lock_path(p));
            lock.map_or(true, |l| l.try_lock().is_ok())
        })
        .collect();
    all.sort();
    all.reverse();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_abandoned_copies_are_offered() {
        let dir = std::env::temp_dir().join(format!("liquidnote-recovery-{}", std::process::id()));
        assert!(left_behind(&dir).is_empty());
        let copy = Copy::new(&dir).unwrap();
        let origin = Origin { path: "/a/b.liquidnote".into(), print: Some(7) };
        copy.write(&Project::default(), Some(origin.clone())).unwrap();
        let path = copy.path.clone();
        assert!(left_behind(&dir).is_empty(), "still in use");
        assert!(Copy::take(path.clone()).is_err());

        drop(copy);
        assert_eq!(left_behind(&dir), std::slice::from_ref(&path));
        let copy = Copy::take(path.clone()).unwrap();
        assert_eq!(store::load_copy(&path).unwrap(), (Project::default(), Some(origin)));
        copy.discard();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
