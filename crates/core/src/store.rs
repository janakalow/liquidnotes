use crate::model::Project;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

pub const EXTENSION: &str = "liquidnote";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    project: Project,
}

/// Save through a temporary file, so a crash cannot leave half a project.
/// PDFs in the project's own folder are stored by file name, so the folder can
/// be moved, or copied between Windows and Mac.
pub fn save(project: &Project, path: &Path) -> io::Result<()> {
    let mut project = project.clone();
    if let Some(dir) = path.parent() {
        for d in &mut project.documents {
            if d.path.parent() == Some(dir) {
                if let Some(name) = d.path.file_name() {
                    d.path = name.into();
                }
            }
        }
    }
    let json = serde_json::to_vec_pretty(&File { version: VERSION, project })?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

pub fn load(path: &Path) -> io::Result<Project> {
    // Absolute, so that saving can tell which PDFs are in the same folder.
    let path = &std::path::absolute(path)?;
    let bad = |m: String| io::Error::new(io::ErrorKind::InvalidData, m);
    let file: File = serde_json::from_slice(&fs::read(path)?)
        .map_err(|e| bad(format!("not a LiquidNote project ({e})")))?;
    if file.version > VERSION {
        return Err(bad("made by a newer version of LiquidNote".into()));
    }
    let mut project = file.project;
    if let Some(dir) = path.parent() {
        for d in &mut project.documents {
            if d.path.is_relative() {
                d.path = dir.join(&d.path);
            }
        }
    }
    Ok(project)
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
}
