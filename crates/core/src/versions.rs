//! Earlier versions of saved projects, kept away from the projects themselves
//! so that they do not crowd synced folders.

use crate::{disk, store, Project};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Versions are at least this far apart, so that a few minutes of saving do
/// not push out everything older.
const APART: Duration = Duration::from_secs(10 * 60);
/// How many of the newest are kept, and for how many days one more each.
const NEWEST: usize = 6;
const DAYS: usize = 7;
const DAY: u64 = 24 * 60 * 60;

pub struct Version {
    pub path: PathBuf,
    pub made: SystemTime,
}

fn folder_of(all: &Path, project: &Path) -> PathBuf {
    let id = disk::fingerprint(project.as_os_str().as_encoded_bytes());
    let name: String = project.file_stem().unwrap_or_default().to_string_lossy().into();
    let name: String = name.chars().take(40).collect();
    all.join(format!("{name}-{id:016x}"))
}

/// The kept versions of a project, newest first.
pub fn list(all: &Path, project: &Path) -> Vec<Version> {
    let Ok(files) = fs::read_dir(folder_of(all, project)) else { return vec![] };
    let mut out: Vec<Version> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == store::EXTENSION))
        .filter_map(|path| {
            let seconds = path.file_stem()?.to_str()?.parse().ok()?;
            Some(Version { path, made: UNIX_EPOCH + Duration::from_secs(seconds) })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v.made));
    out
}

/// Keep `old`, the contents a project's file has now, before it is replaced.
/// Nothing is kept if it is damaged, or, unless `always`, if the newest
/// version is recent.
pub fn keep(all: &Path, project: &Path, old: &[u8], always: bool) -> io::Result<()> {
    keep_at(all, project, old, always, SystemTime::now())
}

fn keep_at(
    all: &Path,
    project: &Path,
    old: &[u8],
    always: bool,
    now: SystemTime,
) -> io::Result<()> {
    let newest = list(all, project).into_iter().next();
    let recent = newest.is_some_and(|v| now.duration_since(v.made).is_ok_and(|d| d < APART));
    if (recent && !always) || store::parse(old).is_err() {
        return Ok(());
    }
    let folder = folder_of(all, project);
    fs::create_dir_all(&folder)?;
    let seconds = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let name = seconds.to_string();
    disk::write(&folder.join(name).with_extension(store::EXTENSION), old)?;
    for v in surplus(&list(all, project)) {
        let _ = fs::remove_file(v);
    }
    Ok(())
}

fn surplus(versions: &[Version]) -> Vec<&Path> {
    let day = |v: &Version| v.made.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / DAY;
    let mut days: Vec<u64> = vec![];
    let mut out = vec![];
    for v in versions.iter().skip(NEWEST) {
        if days.contains(&day(v)) || days.len() == DAYS {
            out.push(v.path.as_path());
        } else {
            days.push(day(v));
        }
    }
    out
}

/// Open an earlier version. Its PDFs are found beside the project itself.
pub fn load(version: &Path, project: &Path) -> io::Result<Project> {
    store::load_as(version, project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_spaced_out_and_thinned() {
        let dir = std::env::temp_dir().join(format!("liquidnote-versions-{}", std::process::id()));
        let project = dir.join("work").join("P.liquidnote");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        let mut p = Project::default();
        p.add_document(project.with_file_name("a.pdf"));
        store::save(&p, &project).unwrap();
        let good = fs::read(&project).unwrap();
        let start = UNIX_EPOCH + Duration::from_secs(20_000 * DAY);
        let at = |minutes: u64| start + Duration::from_secs(60 * minutes);
        let all = dir.join("Versions");

        keep_at(&all, &project, b"damaged", true, at(0)).unwrap();
        assert!(list(&all, &project).is_empty());
        keep_at(&all, &project, &good, false, at(0)).unwrap();
        keep_at(&all, &project, &good, false, at(5)).unwrap();
        assert_eq!(list(&all, &project).len(), 1, "too soon");
        keep_at(&all, &project, &good, true, at(5)).unwrap();
        assert_eq!(list(&all, &project).len(), 2);

        // Every half hour for twenty days.
        for i in 1..=20 * 48 {
            keep_at(&all, &project, &good, false, at(30 * i)).unwrap();
        }
        let left = list(&all, &project);
        assert_eq!(left.len(), NEWEST + DAYS);
        assert_eq!(left[0].made, at(30 * 20 * 48));
        let oldest = left[0].made.duration_since(left.last().unwrap().made).unwrap();
        assert!(oldest > Duration::from_secs(6 * DAY));

        assert_eq!(load(&left[0].path, &project).unwrap(), p);
        assert!(list(&all, &dir.join("other").join("P.liquidnote")).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
