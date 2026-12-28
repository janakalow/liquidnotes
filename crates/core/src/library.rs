//! This computer's own copies of the PDFs in projects. Pages are drawn from
//! these, and safety copies and earlier versions rely on them, so that those
//! stay small. Each file is named after its contents and never changes.

use crate::{
    container::{hash, Hash},
    disk,
};
use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Copies not used for this long are deleted. They are still in the projects.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Says exactly which file a document is, wherever it may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Content {
    #[serde(serialize_with = "to_hex", deserialize_with = "from_hex")]
    pub hash: Hash,
    pub len: u64,
}

fn hex(h: &Hash) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn to_hex<S: Serializer>(h: &Hash, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&hex(h))
}

fn from_hex<'de, D: Deserializer<'de>>(d: D) -> Result<Hash, D::Error> {
    let text = String::deserialize(d)?;
    let mut out = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return Err(D::Error::custom("not a hash"));
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(D::Error::custom)?;
    }
    Ok(out)
}

impl Content {
    pub fn of(bytes: &[u8]) -> Self {
        Self { hash: hash(bytes), len: bytes.len() as u64 }
    }
}

pub struct Library {
    folder: PathBuf,
    /// Held while the app runs, so that no other window deletes anything.
    _in_use: Option<File>,
}

impl Library {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, _in_use: None }
    }

    /// Delete what has not been used for long, unless it is `needed` or another
    /// window is open, and keep other windows from doing so. Nothing is
    /// deleted if it is not known what is needed.
    pub fn start(folder: PathBuf, needed: Option<&HashSet<Hash>>) -> Self {
        let mut library = Self::new(folder);
        let lock = fs::create_dir_all(&library.folder)
            .and_then(|()| File::create(library.folder.join("in-use.lock")));
        if let Ok(lock) = lock {
            if lock.try_lock().is_ok() {
                if let Some(n) = needed {
                    library.sweep(n, SystemTime::now());
                }
                let _ = lock.unlock();
            }
            let _ = lock.try_lock_shared();
            library._in_use = Some(lock);
        }
        library
    }

    fn sweep(&self, needed: &HashSet<Hash>, now: SystemTime) {
        let needed: HashSet<String> = needed.iter().map(hex).collect();
        for f in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let path = f.path();
            // Also what was left when the app stopped halfway through a copy.
            let ours = path.extension().is_some_and(|e| e == "pdf" || e == "tmp");
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let used = f.metadata().and_then(|m| m.modified()).unwrap_or(now);
            let old = now.duration_since(used).is_ok_and(|d| d > UNUSED);
            if ours && old && !needed.contains(&name) {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub fn path(&self, c: &Content) -> PathBuf {
        self.folder.join(hex(&c.hash)).with_extension("pdf")
    }

    /// Whether there is a copy. Asking counts as using it.
    pub fn has(&self, c: &Content) -> bool {
        let path = self.path(c);
        let there = path.metadata().is_ok_and(|m| m.len() == c.len);
        if there {
            let f = File::options().write(true).open(path);
            let _ = f.and_then(|f| f.set_modified(SystemTime::now()));
        }
        there
    }

    pub fn put(&self, bytes: &[u8]) -> io::Result<Content> {
        let c = Content::of(bytes);
        if !self.has(&c) {
            fs::create_dir_all(&self.folder)?;
            disk::write(&self.path(&c), bytes)?;
        }
        Ok(c)
    }

    pub fn put_file(&self, path: &Path) -> io::Result<Content> {
        self.put(&fs::read(path)?)
    }

    /// The contents, if they are here and sound.
    pub fn get(&self, c: &Content) -> Option<Vec<u8>> {
        fs::read(self.path(c)).ok().filter(|b| Content::of(b) == *c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_and_unneeded_copies_go() {
        let dir = std::env::temp_dir().join(format!("liquidnote-library-{}", std::process::id()));
        let l = Library::new(dir.clone());
        let [a, b, c] = ["a", "b", "c"].map(|t| l.put(t.as_bytes()).unwrap());
        assert_eq!(l.get(&a).unwrap(), b"a");
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(serde_json::from_str::<Content>(&json).unwrap(), a);
        let long_ago = SystemTime::now() - UNUSED - Duration::from_secs(60);
        for x in [&a, &b] {
            File::options().write(true).open(l.path(x)).unwrap().set_modified(long_ago).unwrap();
        }
        let needed = HashSet::from([a.hash]);
        drop(Library::start(dir.clone(), None));
        assert!(l.path(&b).exists());
        let first = Library::start(dir.clone(), Some(&needed));
        assert!(l.has(&a) && !l.has(&b) && l.has(&c));
        // While one window is open, another deletes nothing.
        File::options().write(true).open(l.path(&c)).unwrap().set_modified(long_ago).unwrap();
        let second = Library::start(dir.clone(), Some(&needed));
        assert!(l.path(&c).exists());
        drop((first, second));
        fs::write(l.path(&c), "x").unwrap();
        assert!(l.get(&c).is_none(), "changed behind our back");
        fs::remove_dir_all(&dir).unwrap();
    }
}
