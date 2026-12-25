use crate::{disk, model::Project};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const EXTENSION: &str = "liquidnote";
/// The newest kind of file that this app reads.
const VERSION: u32 = 2;

/// Apps that know of only one workspace would drop the others when saving, so
/// projects that have more must not open there.
fn version_of(p: &Project) -> u32 {
    if p.has_usual_workspaces() {
        1
    } else {
        2
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    /// Only in safety copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
    project: Project,
}

/// The file that a safety copy belongs to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub path: PathBuf,
    /// The fingerprint of that file when it was last read or written.
    pub print: Option<u64>,
}

/// Save a project, and return the fingerprint of its file. PDFs in the
/// project's own folder are stored by file name, so the folder can be moved,
/// or copied between Windows and Mac.
pub fn save(project: &Project, path: &Path) -> io::Result<u64> {
    save_from(project, path, None)
}

/// Save a safety copy that remembers which file it belongs to.
pub fn save_from(project: &Project, path: &Path, origin: Option<Origin>) -> io::Result<u64> {
    let mut project = project.clone();
    // Anything unsound would make a file that cannot be opened again.
    project.repair();
    if let Some(dir) = path.parent() {
        for d in &mut project.documents {
            if d.path.parent() == Some(dir) {
                if let Some(name) = d.path.file_name() {
                    d.path = name.into();
                }
            }
        }
    }
    let json = serde_json::to_vec_pretty(&File { version: version_of(&project), origin, project })?;
    parse(&json)?;
    disk::write(path, &json)?;
    Ok(disk::fingerprint(&json))
}

fn read(bytes: &[u8]) -> io::Result<File> {
    let bad = |m: String| io::Error::new(io::ErrorKind::InvalidData, m);
    let mut file: File = serde_json::from_slice(bytes)
        .map_err(|e| bad(format!("it is damaged or is not a LiquidNote project ({e})")))?;
    if file.version > VERSION {
        return Err(bad("it was made by a newer version of LiquidNote".into()));
    }
    file.project.repair();
    Ok(file)
}

/// The project in the contents of a file.
pub fn parse(bytes: &[u8]) -> io::Result<Project> {
    read(bytes).map(|f| f.project)
}

fn find_documents(project: &mut Project, file: &Path) -> io::Result<()> {
    // Absolute, so that saving can tell which PDFs are in the same folder.
    let file = std::path::absolute(file)?;
    if let Some(dir) = file.parent() {
        for d in &mut project.documents {
            if d.path.is_relative() {
                d.path = dir.join(&d.path);
            }
        }
    }
    Ok(())
}

/// Open a project, with the fingerprint of its file.
pub fn open(path: &Path) -> io::Result<(Project, u64)> {
    let bytes = fs::read(path)?;
    let mut project = parse(&bytes)?;
    find_documents(&mut project, path)?;
    Ok((project, disk::fingerprint(&bytes)))
}

pub fn load(path: &Path) -> io::Result<Project> {
    open(path).map(|p| p.0)
}

/// Open a copy of a project as if it were where the project is.
pub fn load_as(copy: &Path, project: &Path) -> io::Result<Project> {
    let mut p = parse(&fs::read(copy)?)?;
    find_documents(&mut p, project)?;
    Ok(p)
}

/// Open a safety copy, and learn which file it belongs to.
pub fn load_copy(path: &Path) -> io::Result<(Project, Option<Origin>)> {
    let mut f = read(&fs::read(path)?)?;
    find_documents(&mut f.project, path)?;
    Ok((f.project, f.origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_from_before_formatting_still_open() {
        let mut p = Project::default();
        let id = p.add_card(crate::CardKind::Note, 1.0, 2.0, 3.0);
        p.card_mut(id).unwrap().note = "hello".into();
        let plain = serde_json::to_string(&p).unwrap();
        assert!(!plain.contains("format"), "plain cards are saved as they always were");
        assert_eq!(serde_json::from_str::<Project>(&plain).unwrap(), p);

        p.card_mut(id).unwrap().note_format.apply(5, 1..3, |s| s.size = 20.0);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn only_projects_with_more_workspaces_need_a_newer_app() {
        let mut p = Project::default();
        p.add_card(crate::CardKind::Note, 1.0, 2.0, 3.0);
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("workspace") && !json.contains("current"));
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
        assert_eq!(version_of(&p), 1);
        p.add_workspace();
        p.add_card(crate::CardKind::Note, 1.0, 2.0, 3.0);
        assert_eq!(version_of(&p), 2);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn pictures_are_saved_with_the_project() {
        let mut p = Project::default();
        let data: Vec<u8> = (0..=255).collect();
        let i = crate::Picture { width: 2, height: 3, format: "png".into(), data: data.into() };
        p.add_card(crate::CardKind::Picture(i), 1.0, 2.0, 3.0);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn a_moved_folder_still_finds_its_pdfs() {
        let root = std::env::temp_dir().join(format!("liquidnote-test-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        let mut p = Project::default();
        p.add_document(a.join("paper.pdf"));
        save(&p, &a.join("x.liquidnote")).unwrap();
        assert_eq!(load(&a.join("x.liquidnote")).unwrap(), p);
        fs::rename(&a, &b).unwrap();
        let moved = load(&b.join("x.liquidnote")).unwrap();
        assert_eq!(moved.documents[0].path, b.join("paper.pdf"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_project_opened_by_a_relative_path_keeps_its_documents() {
        let dir = Path::new("target/relative-project-test");
        fs::create_dir_all(dir).unwrap();
        let file = dir.join("P.liquidnote");
        let mut p = Project::default();
        let whole = std::path::absolute(dir.join("a.pdf")).unwrap();
        p.add_document(whole.clone());
        save(&p, &std::path::absolute(&file).unwrap()).unwrap();
        for _ in 0..2 {
            let p = load(&file).unwrap();
            assert_eq!(p.documents[0].path, whole);
            save(&p, &std::path::absolute(&file).unwrap()).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unsound_numbers_never_reach_the_file() {
        let dir = std::env::temp_dir().join(format!("liquidnote-sound-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("P.liquidnote");
        let mut p = Project::default();
        let id = p.add_card(crate::CardKind::Note, f32::NAN, 2.0, f32::INFINITY);
        p.card_mut(id).unwrap().note = "kept".into();
        let print = save(&p, &file).unwrap();
        let (back, same) = open(&file).unwrap();
        assert_eq!(print, same);
        assert_eq!(back.cards[0].note, "kept");
        // Cut short, as by a power cut in an app that writes in place.
        let whole = fs::read(&file).unwrap();
        for n in [0, 1, whole.len() / 2, whole.len() - 1] {
            assert!(parse(&whole[..n]).is_err());
        }
        assert!(parse(&vec![0; whole.len()]).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
