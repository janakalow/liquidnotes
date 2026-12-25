//! The projects opened or saved last, remembered between runs.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

const LIMIT: usize = 10;

/// Newest first. Nothing remembered, or an unreadable list, is an empty list.
pub fn load(list: &Path) -> Vec<PathBuf> {
    fs::read(list).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Put a project at the top. The list is read again first, because another
/// window may have changed it.
pub fn add(list: &Path, project: &Path) -> io::Result<()> {
    let mut all = load(list);
    all.retain(|p| p != project);
    all.insert(0, project.to_owned());
    all.truncate(LIMIT);
    save(list, &all)
}

pub fn remove(list: &Path, project: &Path) -> io::Result<()> {
    let mut all = load(list);
    all.retain(|p| p != project);
    save(list, &all)
}

pub fn clear(list: &Path) -> io::Result<()> {
    save(list, &[])
}

fn save(list: &Path, all: &[PathBuf]) -> io::Result<()> {
    if let Some(dir) = list.parent() {
        fs::create_dir_all(dir)?;
    }
    crate::disk::write(list, &serde_json::to_vec_pretty(all)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_repeats() {
        let dir = std::env::temp_dir().join(format!("liquidnote-recent-{}", std::process::id()));
        let list = dir.join("deep").join("recent.json");
        assert!(load(&list).is_empty());
        for i in 0..12 {
            add(&list, Path::new(&format!("{i}"))).unwrap();
        }
        add(&list, Path::new("5")).unwrap();
        let all = load(&list);
        assert_eq!(all.len(), LIMIT);
        assert_eq!(all[..3], ["5", "11", "10"].map(PathBuf::from));
        remove(&list, Path::new("5")).unwrap();
        assert_eq!(load(&list)[0], Path::new("11"));
        fs::write(&list, "damaged").unwrap();
        assert!(load(&list).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
