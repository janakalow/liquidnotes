//! Projects as files. A file holds the notes and the PDFs, see `container.rs`.

use crate::{
    container::{hash, write_block, Block, Contents, Hash, Header, Kind, Reader, MAGIC},
    disk,
    library::{Content, Library},
    model::{CardKind, Id, Project},
    picture::Bytes,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fs::{self, File},
    hash::{BuildHasher, RandomState},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const EXTENSION: &str = "lnproj";
/// Files of earlier versions of the app. They are read, but never written.
pub const OLD_EXTENSION: &str = "liquidnote";
/// The newest kind of file that this app reads. The old files were 1 and 2.
const VERSION: u32 = 3;

/// Files at least this large are saved by adding to them when nobody asked.
const LARGE: u64 = 16 << 20;
/// How many saves may be added before the file is written afresh.
const MOST_SAVES: usize = 40;

pub fn is_project(path: &Path) -> bool {
    let e = path.extension().unwrap_or_default();
    e.eq_ignore_ascii_case(EXTENSION) || e.eq_ignore_ascii_case(OLD_EXTENSION)
}

/// The file that a safety copy belongs to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub path: PathBuf,
    /// The fingerprint of that file when it was last read or written.
    pub print: Option<u64>,
}

/// What an opened file was like.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Damage was found, and all of it undone.
    pub repaired: bool,
    /// The newest save could not be read, so this is an earlier one.
    pub earlier: bool,
    /// What could not be recovered, in words.
    pub lost: Vec<String>,
    /// PDFs that were not in the file and could not be found.
    pub missing: Vec<String>,
    /// Why the PDFs could not be unpacked, if so.
    pub trouble: Option<String>,
}

pub struct Opened {
    pub project: Project,
    pub origin: Option<Origin>,
    pub print: u64,
    /// The file is of the kind that is no longer written.
    pub old: bool,
    pub report: Report,
}

pub struct Saved {
    pub print: u64,
    /// PDFs that could not be found, so they are not in the file.
    pub absent: Vec<String>,
}

fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

// ---- Notes as lines ----
//
// Every line is a checksum and a thing in JSON, so a damaged line costs only
// itself. What matters most is there twice, at the start and at the end.

/// What the lines are about, and everything in a project that is not a list.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Head {
    version: u32,
    /// Whether the PDFs should be in the file.
    #[serde(default)]
    whole: bool,
    /// Documents whose PDFs could not be found when saving.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    absent: Vec<Id>,
    /// How many of each thing there are.
    #[serde(default)]
    counts: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
    #[serde(default)]
    rest: Map<String, Value>,
}

const HEAD: &str = "head";
const DOCUMENTS: &str = "documents";
const LISTS: [&str; 6] = [DOCUMENTS, "cards", "highlights", "links", "page_links", "folds"];

fn to_lines(project: &Project, mut head: Head) -> io::Result<Vec<u8>> {
    let Value::Object(mut rest) = serde_json::to_value(project)? else { unreachable!() };
    let lists = LISTS.map(|k| match rest.remove(k) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    });
    head.counts = LISTS.iter().zip(&lists).map(|(k, l)| ((*k).into(), l.len().into())).collect();
    head.rest = rest;
    let mut out = vec![];
    let mut add = |kind: &str, v: &Value| -> io::Result<()> {
        let json = serde_json::to_vec(&(kind, v))?;
        write!(out, "{:08x} ", crc32fast::hash(&json))?;
        out.extend(json);
        out.push(b'\n');
        Ok(())
    };
    let head = serde_json::to_value(head)?;
    add(HEAD, &head)?;
    for (kind, list) in LISTS.iter().zip(&lists) {
        list.iter().try_for_each(|v| add(kind, v))?;
    }
    lists[0].iter().try_for_each(|v| add(DOCUMENTS, v))?;
    add(HEAD, &head)?;
    Ok(out)
}

/// A project, what was said about it, and how many things are gone from each
/// list.
type Found = (Project, Head, Vec<(&'static str, usize)>);

/// What can be had from the lines that are sound. `None` if no line is sound.
fn from_lines(bytes: &[u8]) -> io::Result<Option<Found>> {
    let mut head: Option<Head> = None;
    let mut lists = LISTS.map(|_| Vec::<Value>::new());
    for line in bytes.split(|b| *b == b'\n') {
        let Some((sum, json)) = line.split_at_checked(9) else { continue };
        if format!("{:08x} ", crc32fast::hash(json)).as_bytes() != sum {
            continue;
        }
        let Ok((kind, v)) = serde_json::from_slice::<(String, Value)>(json) else { continue };
        if kind == HEAD {
            // Read the version alone first: the rest may be of a newer kind.
            if v["version"].as_u64().is_some_and(|n| n > VERSION.into()) {
                return Err(bad("it was made by a newer version of LiquidNote"));
            }
            head = head.or(serde_json::from_value(v).ok());
        } else if let Some(i) = LISTS.iter().position(|k| *k == kind) {
            let twice = i == 0 && lists[0].iter().any(|d| d["id"] == v["id"]);
            if !twice {
                lists[i].push(v);
            }
        }
    }
    if head.is_none() && lists.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let known = head.is_some();
    let head = head.unwrap_or_else(|| Head { whole: true, ..Head::default() });
    let mut gone = vec![];
    for (k, l) in LISTS.iter().zip(&lists) {
        let n = head.counts.get(*k).and_then(Value::as_u64).unwrap_or(0) as usize;
        if n > l.len() {
            gone.push((*k, n - l.len()));
        }
    }
    if !known {
        gone.push((HEAD, 1));
    }
    let mut all = head.rest.clone();
    for (k, l) in LISTS.iter().zip(lists) {
        all.insert((*k).into(), l.into());
    }
    let mut project: Project =
        serde_json::from_value(all.into()).map_err(|e| bad(e.to_string()))?;
    project.repair();
    Ok(Some((project, head, gone)))
}

/// Take the pictures out, leaving their hashes, because they are kept once
/// however often the notes are saved.
fn take_pictures(p: &mut Project) -> Vec<(Hash, Bytes)> {
    let mut out: Vec<(Hash, Bytes)> = vec![];
    for c in &mut p.cards {
        if let CardKind::Picture(i) = &mut c.kind {
            let h = hash(&i.data);
            let data = std::mem::replace(&mut i.data, h.to_vec().into());
            if out.iter().all(|o| o.0 != h) {
                out.push((h, data));
            }
        }
    }
    out
}

// ---- Saving ----

/// Where the bytes of a PDF can be had from.
struct Sources<'a> {
    library: &'a Library,
    file: Option<(&'a Reader, &'a [Block])>,
}

impl Sources<'_> {
    fn pdf(&self, content: &Content, path: &Path) -> Option<Vec<u8>> {
        let in_file = || {
            let (r, blocks) = self.file?;
            find(r, blocks, &content.hash).filter(|c| c.complete).map(|c| c.bytes)
        };
        self.library.get(content).or_else(in_file).or_else(|| original(content, path))
    }
}

/// The file that was added, if it is still there and still the same.
fn original(content: &Content, path: &Path) -> Option<Vec<u8>> {
    path.metadata().ok().filter(|m| m.len() == content.len)?;
    fs::read(path).ok().filter(|b| Content::of(b) == *content)
}

fn find(r: &Reader, blocks: &[Block], hash: &Hash) -> Option<Contents> {
    let same: Vec<Block> = blocks
        .iter()
        .filter(|b| b.header.hash == *hash && b.header.kind != Kind::Notes)
        .cloned()
        .collect();
    r.contents(&same)
}

fn token() -> u64 {
    // Seeded by the system, so no two are the same.
    RandomState::new().hash_one(std::time::SystemTime::now())
}

/// Save a project with its PDFs. `quick` is for saving that nobody asked for:
/// large files are then added to instead of written afresh.
pub fn save(project: &Project, path: &Path, library: &Library, quick: bool) -> io::Result<Saved> {
    // A damaged file is not kept open, for it could not be replaced then.
    let old = Reader::open(path).ok().and_then(|r| Some((r.walk()?, r)));
    let sound = old.as_ref().map(|(blocks, r)| (r, &blocks[..]));
    let last = old.iter().flat_map(|o| &o.0).map(|b| b.header.save).max().unwrap_or(0);
    let job = Job::new(project, None, Some(Sources { library, file: sound }), last + 1);
    if let (true, Some((r, blocks))) = (quick, sound) {
        let saves: HashSet<u64> = blocks.iter().map(|b| b.header.save).collect();
        if r.size() >= LARGE && saves.len() < MOST_SAVES {
            // If the file cannot be added to, writing it afresh may still work.
            if let Ok(saved) = job.add_to(path, r, blocks) {
                return Ok(saved);
            }
        }
    }
    job.write(path)
}

/// Save only the notes and pictures, for copies on this computer. The PDFs
/// are in the library.
pub fn save_notes(project: &Project, path: &Path, origin: Option<Origin>) -> io::Result<()> {
    Job::new(project, origin, None, 1).write(path).map(|_| ())
}

struct Job<'a> {
    project: Project,
    pictures: Vec<(Hash, Bytes)>,
    origin: Option<Origin>,
    sources: Option<Sources<'a>>,
    id: (u64, u64),
}

impl<'a> Job<'a> {
    fn new(
        project: &Project,
        origin: Option<Origin>,
        sources: Option<Sources<'a>>,
        save: u64,
    ) -> Self {
        let mut project = project.clone();
        // Anything unsound would make a file that cannot be opened again.
        project.repair();
        let pictures = take_pictures(&mut project);
        Self { project, pictures, origin, sources, id: (save, token()) }
    }

    /// Write every PDF that `there` does not have, and return the documents
    /// that could not be found.
    fn pdfs(&self, f: &mut impl Write, there: &HashSet<Hash>) -> io::Result<Vec<Id>> {
        let mut absent = vec![];
        let mut done = there.clone();
        let Some(sources) = &self.sources else { return Ok(absent) };
        for d in &self.project.documents {
            let Some(c) = d.content else {
                absent.push(d.id);
                continue;
            };
            if done.contains(&c.hash) {
                continue;
            }
            match sources.pdf(&c, &d.path) {
                Some(b) => {
                    write_block(f, Kind::Pdf, self.id, &d.title, c.hash, &b)?;
                    done.insert(c.hash);
                }
                None => absent.push(d.id),
            }
        }
        Ok(absent)
    }

    fn pictures(&self, f: &mut impl Write, there: &HashSet<Hash>) -> io::Result<()> {
        for (h, data) in self.pictures.iter().filter(|p| !there.contains(&p.0)) {
            write_block(f, Kind::Picture, self.id, "", *h, data)?;
        }
        Ok(())
    }

    fn notes(&self, absent: Vec<Id>) -> io::Result<Vec<u8>> {
        let whole = self.sources.is_some();
        let origin = self.origin.clone();
        let head = Head { version: VERSION, whole, absent, origin, ..Head::default() };
        let lines = to_lines(&self.project, head)?;
        match from_lines(&lines)? {
            Some((p, _, gone)) if p == self.project && gone.is_empty() => Ok(lines),
            _ => Err(io::Error::other("the notes could not be put into a file")),
        }
    }

    fn write_notes(&self, f: &mut impl Write, lines: &[u8]) -> io::Result<Header> {
        write_block(f, Kind::Notes, self.id, "", hash(lines), lines)
    }

    fn saved(&self, path: &Path, absent: &[Id]) -> io::Result<Saved> {
        let title = |d: &Id| self.project.document(*d).map(|d| d.title.clone());
        let absent = absent.iter().filter_map(title).collect();
        Ok(Saved { print: Reader::open(path)?.print(), absent })
    }

    fn write(&self, path: &Path) -> io::Result<Saved> {
        let mut absent = vec![];
        let fill = |f: &mut File| {
            let mut f = BufWriter::with_capacity(1 << 20, f);
            f.write_all(&MAGIC)?;
            // The notes go first and last, far from each other. Which PDFs
            // are absent is known only for the last one, which counts.
            let first = self.notes(vec![])?;
            self.write_notes(&mut f, &first)?;
            self.pictures(&mut f, &HashSet::new())?;
            absent = self.pdfs(&mut f, &HashSet::new())?;
            let last = self.notes(absent.clone())?;
            self.write_notes(&mut f, &last)?;
            f.flush()
        };
        disk::write_with(path, fill, |tmp| {
            let r = Reader::open(tmp)?;
            let sound = r.walk().is_some_and(|b| is_untouched(&r, &b));
            if let Some((old, _)) = self.sources.as_ref().and_then(|s| s.file) {
                old.close();
            }
            Ok(sound)
        })?;
        self.saved(path, &absent)
    }

    /// Add what is new after the end. Nothing that is there is touched, so if
    /// this is cut short the save before it is still whole.
    fn add_to(&self, path: &Path, old: &Reader, blocks: &[Block]) -> io::Result<Saved> {
        let there: HashSet<Hash> = blocks.iter().map(|b| b.header.hash).collect();
        let mut file = File::options().write(true).open(path)?;
        let end = old.size();
        let mut add = || {
            if file.metadata()?.len() != end {
                return Err(io::Error::other("the file has changed"));
            }
            file.seek(SeekFrom::Start(end))?;
            let mut f = BufWriter::with_capacity(1 << 20, &mut file);
            self.pictures(&mut f, &there)?;
            let absent = self.pdfs(&mut f, &there)?;
            let lines = self.notes(absent.clone())?;
            self.write_notes(&mut f, &lines)?;
            self.write_notes(&mut f, &lines)?;
            f.flush()?;
            drop(f);
            disk::sync(&file)?;
            let r = Reader::open(path)?;
            let all = r.walk().unwrap_or_default();
            let new: Vec<Block> = all.into_iter().filter(|b| b.at >= end as i64).collect();
            if new.is_empty() || !is_untouched(&r, &new) {
                return Err(io::Error::other("the disk did not keep what was written"));
            }
            self.saved(path, &absent)
        };
        let done = add();
        if done.is_err() && file.metadata().is_ok_and(|m| m.len() > end) {
            let _ = file.set_len(end).and_then(|()| file.sync_all());
        }
        done
    }
}

fn is_untouched(r: &Reader, blocks: &[Block]) -> bool {
    blocks.iter().all(|b| r.contents(std::slice::from_ref(b)).is_some_and(|c| c.untouched))
}

// ---- Opening ----

/// The fingerprint of a file, if there is one.
pub fn print(path: &Path) -> io::Result<Option<u64>> {
    match Reader::open(path) {
        Ok(r) => Ok(Some(r.print())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

struct Notes {
    project: Project,
    head: Head,
    report: Report,
    reader: Reader,
    blocks: Vec<Block>,
    old: bool,
}

/// The notes in a file with their pictures, without looking at the PDFs.
/// Old files look for their PDFs beside `home`.
fn notes(path: &Path, home: &Path) -> io::Result<Notes> {
    let reader = Reader::open(path)?;
    let walked = reader.walk();
    let sound = walked.is_some();
    let blocks = walked.unwrap_or_else(|| reader.search());
    if blocks.is_empty() {
        if reader.is_ours() {
            return Err(bad("nothing in it could be recovered"));
        }
        let (project, origin) = parse_old(&fs::read(path)?, home)?;
        let (head, report) = (Head { origin, ..Head::default() }, Report::default());
        return Ok(Notes { project, head, report, reader, blocks, old: true });
    }
    let mut report = Report { repaired: !sound, ..Report::default() };

    // Newest first; the last of two copies knows more, so it leads.
    let mut saves: Vec<&Header> =
        blocks.iter().map(|b| &b.header).filter(|h| h.kind == Kind::Notes).rev().collect();
    saves.sort_by_key(|h| std::cmp::Reverse(h.save));
    let newest = blocks.iter().map(|b| b.header.save).max();
    let mut best: Option<(usize, Found)> = None;
    let mut tried: Vec<Hash> = vec![];
    for h in saves {
        if tried.contains(&h.hash) {
            continue;
        }
        tried.push(h.hash);
        let same: Vec<Block> = blocks.iter().filter(|b| b.header.hash == h.hash).cloned().collect();
        let Some(c) = reader.contents(&same) else { continue };
        report.repaired |= !c.untouched;
        let Some(found) = from_lines(&c.bytes)? else { continue };
        if found.2.is_empty() {
            report.earlier = Some(h.save) != newest;
            best = Some((0, found));
            break;
        }
        // Not all of it, so go on looking for a save that is whole.
        let gone = found.2.iter().map(|g| g.1).sum();
        if best.as_ref().is_none_or(|b| gone < b.0) {
            best = Some((gone, found));
        }
    }
    let (mut project, head) = match best {
        Some((_, (project, head, gone))) => {
            for (what, n) in gone {
                let (one, many) = match what {
                    DOCUMENTS => ("PDF from the list", "PDFs from the list"),
                    "cards" => ("card", "cards"),
                    "highlights" => ("highlight", "highlights"),
                    "links" | "page_links" => ("link", "links"),
                    "folds" => ("fold", "folds"),
                    _ => {
                        report.lost.push("the names of the workspaces".into());
                        continue;
                    }
                };
                report.lost.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
            (project, head)
        }
        // The notes are gone, but the PDFs may still be there.
        None => {
            let mut project = Project::default();
            for h in blocks.iter().map(|b| &b.header).filter(|h| h.kind == Kind::Pdf) {
                let content = Content { hash: h.hash, len: h.len };
                let name = if h.name.is_empty() { "Recovered PDF" } else { &h.name };
                project.add_pdf(name.into(), Some(content));
            }
            if project.documents.is_empty() {
                return Err(bad("nothing in it could be recovered"));
            }
            for d in &mut project.documents {
                d.title = d.path.to_string_lossy().into_owned();
            }
            report.lost.push("all notes, excerpts and links".into());
            (project, Head { whole: true, ..Head::default() })
        }
    };

    let mut lost = 0;
    for c in &mut project.cards {
        let CardKind::Picture(i) = &mut c.kind else { continue };
        let Ok(h) = Hash::try_from(&i.data[..]) else { continue };
        let found = find(&reader, &blocks, &h);
        report.repaired |= found.as_ref().is_none_or(|f| !f.untouched);
        match found.filter(|f| f.complete) {
            Some(f) => i.data = f.bytes.into(),
            None => {
                lost += 1;
                c.kind = CardKind::Note;
                let gap = if c.note.is_empty() { "" } else { "\n\n" };
                c.note += &format!("{gap}[A picture here could not be recovered.]");
            }
        }
    }
    if lost > 0 {
        report.lost.push(format!("{lost} picture{}", if lost > 1 { "s" } else { "" }));
    }
    Ok(Notes { project, head, report, reader, blocks, old: false })
}

/// The notes in a file and, for a safety copy, which file it belongs to.
pub fn read_notes(path: &Path) -> io::Result<(Project, Option<Origin>)> {
    notes(path, path).map(|n| (n.project, n.head.origin))
}

/// Open a project and put its PDFs in the library. `near` is another file
/// that may have them, for copies without PDFs.
pub fn open(path: &Path, library: &Library, near: Option<&Path>) -> io::Result<Opened> {
    let Notes { mut project, head, mut report, reader, blocks, old } =
        notes(path, near.unwrap_or(path))?;
    let near = near.and_then(|p| Reader::open(p).ok()).filter(Reader::is_ours);
    let near = near.map(|r| (r.walk().unwrap_or_else(|| r.search()), r));
    for d in &mut project.documents {
        let Some(content) = d.content else {
            match library.put_file(&d.path) {
                Ok(c) => d.content = Some(c),
                Err(e) if d.path.is_file() => report.trouble = Some(e.to_string()),
                Err(_) => report.missing.push(d.title.clone()),
            }
            continue;
        };
        let should = head.whole && !head.absent.contains(&d.id);
        let found = find(&reader, &blocks, &content.hash);
        report.repaired |= should && found.as_ref().is_none_or(|f| !f.untouched);
        let put = |bytes: &[u8]| library.put(bytes);
        let (whole, part) = match found {
            Some(f) if f.complete => (Some(f.bytes), None),
            f => (None, f.map(|f| f.bytes)),
        };
        let kept = if whole.is_none() && library.get(&content).is_some() {
            Ok(content)
        } else if let Some(b) = whole
            .or_else(|| {
                near.as_ref()
                    .and_then(|(b, r)| find(r, b, &content.hash))
                    .filter(|c| c.complete)
                    .map(|c| c.bytes)
            })
            .or_else(|| original(&content, &d.path))
        {
            put(&b)
        } else if let Some(b) = part.filter(|b| b.iter().any(|x| *x != 0)) {
            // Damaged PDFs can often still be read in part.
            report.lost.push(format!("part of the PDF “{}”", d.title));
            put(&b)
        } else {
            if should {
                report.lost.push(format!("the PDF “{}”", d.title));
            } else {
                report.missing.push(d.title.clone());
            }
            continue;
        };
        match kept {
            Ok(c) => d.content = Some(c),
            Err(e) => report.trouble = Some(e.to_string()),
        }
    }
    Ok(Opened { project, origin: head.origin, print: reader.print(), old, report })
}

// ---- Files of earlier versions of the app ----

#[derive(Serialize, Deserialize)]
struct OldFile {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
    project: Project,
}

fn parse_old(bytes: &[u8], home: &Path) -> io::Result<(Project, Option<Origin>)> {
    let f: OldFile = serde_json::from_slice(bytes)
        .map_err(|e| bad(format!("it is damaged or is not a LiquidNote project ({e})")))?;
    if f.version >= VERSION {
        return Err(bad("it was made by a newer version of LiquidNote"));
    }
    let mut project = f.project;
    project.repair();
    // PDFs in the project's own folder were kept by file name alone.
    if let Some(dir) = std::path::absolute(home)?.parent() {
        for d in &mut project.documents {
            if d.path.is_relative() {
                d.path = dir.join(&d.path);
            }
        }
    }
    Ok((project, f.origin))
}
