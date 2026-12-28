//! The file that holds a project: a row of blocks, each of which can be found,
//! checked and mended by itself.
//!
//! A block has a header, a table of checksums, the contents in pieces, spare
//! pieces, the table again and the header again. The checksums tell which
//! pieces are damaged, and any piece can be worked out again from any spare
//! one (Reed-Solomon), as long as no more are lost than there are spares.
//! Blocks start with a mark, so they are found even when everything around
//! them is gone.
//!
//! All numbers are little-endian.

use memchr::memmem;
use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Begins every file. The bytes that are not text show at once whether
/// something treated the file as text and changed its line ends.
pub const MAGIC: [u8; 16] = *b"\x89LNPROJ\r\n\x1a\n\0\0\0\0\x01";
/// Begins every header. Nothing else is likely to hold these bytes.
const MARK: [u8; 16] = *b"\xf5\x1e\xc3LN\x9d\x02\xb7\xe8block\xfa\x0c";
const HEADER: usize = 192;
const NAME: usize = 64;
/// Contents are cut into at most this many pieces.
const MOST_PIECES: u64 = 2048;
const SMALLEST_PIECE: u64 = 1024;

pub type Hash = [u8; 32];

pub fn hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Notes,
    Pdf,
    Picture,
}

/// What a block says about itself, the same at its start and its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub kind: Kind,
    /// Goes up with every save. Only the newest notes count.
    pub save: u64,
    /// Differs between any two saves, also of different files.
    pub token: u64,
    pub len: u64,
    pub hash: Hash,
    /// What to call the contents if the notes are lost.
    pub name: String,
    piece: u32,
    spares: u32,
}

impl Header {
    fn pieces(&self) -> usize {
        self.len.div_ceil(u64::from(self.piece)).max(1) as usize
    }
    fn all_pieces(&self) -> usize {
        self.pieces() + self.spares as usize
    }
    fn table(&self) -> u64 {
        (self.all_pieces() as u64 + 1) * 4
    }
    /// The size of the whole block.
    fn size(&self) -> u64 {
        2 * (HEADER as u64 + self.table()) + self.all_pieces() as u64 * u64::from(self.piece)
    }

    fn write(&self, last: bool) -> [u8; HEADER] {
        let mut b = [0; HEADER];
        b[..16].copy_from_slice(&MARK);
        b[16] = match self.kind {
            Kind::Notes => 1,
            Kind::Pdf => 2,
            Kind::Picture => 3,
        };
        b[17] = last.into();
        b[20..24].copy_from_slice(&self.piece.to_le_bytes());
        b[24..28].copy_from_slice(&self.spares.to_le_bytes());
        b[32..40].copy_from_slice(&self.len.to_le_bytes());
        b[40..48].copy_from_slice(&self.save.to_le_bytes());
        b[48..56].copy_from_slice(&self.token.to_le_bytes());
        b[56..88].copy_from_slice(&self.hash);
        b[88..88 + self.name.len()].copy_from_slice(self.name.as_bytes());
        let crc = crc32fast::hash(&b[..HEADER - 4]);
        b[HEADER - 4..].copy_from_slice(&crc.to_le_bytes());
        b
    }

    /// A header, and whether it is the one at the end of its block.
    fn read(b: &[u8]) -> Option<(Self, bool)> {
        let b: &[u8; HEADER] = b.get(..HEADER)?.try_into().ok()?;
        let four = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let eight = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        if b[..16] != MARK || crc32fast::hash(&b[..HEADER - 4]) != four(HEADER - 4) {
            return None;
        }
        let name = &b[88..88 + NAME];
        let name = &name[..name.iter().position(|c| *c == 0).unwrap_or(NAME)];
        let h = Self {
            kind: match b[16] {
                1 => Kind::Notes,
                2 => Kind::Pdf,
                3 => Kind::Picture,
                _ => return None,
            },
            piece: four(20),
            spares: four(24),
            len: eight(32),
            save: eight(40),
            token: eight(48),
            hash: b[56..88].try_into().unwrap(),
            name: String::from_utf8_lossy(name).into_owned(),
        };
        // Never trust sizes that could not have been written.
        let sound = h.piece >= 64
            && h.piece.is_multiple_of(64)
            && h.len <= 1 << 40
            && h.len.div_ceil(u64::from(h.piece)) <= MOST_PIECES
            && u64::from(h.spares) <= MOST_PIECES;
        sound.then_some((h, b[17] == 1))
    }
}

/// Make a block and write it. `hash` is that of the bytes.
pub fn write_block(
    to: &mut impl Write,
    kind: Kind,
    (save, token): (u64, u64),
    name: &str,
    hash: Hash,
    bytes: &[u8],
) -> io::Result<Header> {
    let len = bytes.len() as u64;
    let mut piece = SMALLEST_PIECE;
    while len.div_ceil(piece) > MOST_PIECES {
        piece *= 2;
    }
    let pieces = len.div_ceil(piece).max(1) as usize;
    // Notes are small and cannot be had again, so they get more. Even the
    // smallest block outlives the loss of a whole sector of the disk.
    let spares = if kind == Kind::Notes { pieces.div_ceil(2) } else { pieces.div_ceil(16) }.max(8);
    let mut end = name.len().min(NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].to_owned();
    let spares_count = spares as u32;
    let h =
        Header { kind, save, token, len, hash, name, piece: piece as u32, spares: spares_count };

    let piece = piece as usize;
    let mut last = vec![0; piece];
    let rest = &bytes[(pieces - 1) * piece..];
    last[..rest.len()].copy_from_slice(rest);
    let all = || bytes.chunks(piece).take(pieces - 1).chain([&last[..]]);
    let mut maker = ReedSolomonEncoder::new(pieces, spares, piece).map_err(io::Error::other)?;
    for p in all() {
        maker.add_original_shard(p).map_err(io::Error::other)?;
    }
    let made = maker.encode().map_err(io::Error::other)?;
    let mut table: Vec<u8> = vec![];
    for p in all().chain(made.recovery_iter()) {
        table.extend(crc32fast::hash(p).to_le_bytes());
    }
    table.extend(crc32fast::hash(&table).to_le_bytes());

    to.write_all(&h.write(false))?;
    to.write_all(&table)?;
    for p in all().chain(made.recovery_iter()) {
        to.write_all(p)?;
    }
    to.write_all(&table)?;
    to.write_all(&h.write(true))?;
    Ok(h)
}

/// A block, and where it starts. That is before the file if its start is gone.
#[derive(Clone, Debug)]
pub struct Block {
    pub at: i64,
    pub header: Header,
}

/// The contents of a block, as good as they can be had.
pub struct Contents {
    pub bytes: Vec<u8>,
    /// Exactly what was saved.
    pub complete: bool,
    /// No part of the block was damaged.
    pub untouched: bool,
}

pub struct Reader {
    /// `None` once closed.
    file: RefCell<Option<File>>,
    len: u64,
}

impl Reader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file: RefCell::new(Some(file)), len })
    }

    /// Let go of the file. Windows does not replace a file that is open.
    pub fn close(&self) {
        *self.file.borrow_mut() = None;
    }

    /// Part of the file, with zeros for what lies outside it or cannot be read.
    fn read(&self, at: i64, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        let from = at.max(0);
        let to = at.saturating_add(len as i64).min(self.len as i64);
        if from >= to {
            return out;
        }
        let part = &mut out[(from - at) as usize..(to - at) as usize];
        let mut f = self.file.borrow_mut();
        let Some(f) = f.as_mut() else { return out };
        let mut read = |at: u64, b: &mut [u8]| {
            f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(b)).is_ok()
        };
        if !read(from as u64, part) {
            // A disk that fails in one place may still give the rest.
            for (i, b) in part.chunks_mut(4096).enumerate() {
                if !read(from as u64 + i as u64 * 4096, b) {
                    b.fill(0);
                }
            }
        }
        out
    }

    pub fn is_ours(&self) -> bool {
        self.read(0, MAGIC.len()) == MAGIC
    }

    /// The blocks of a file whose headers all follow on from one another to
    /// its very end.
    pub fn walk(&self) -> Option<Vec<Block>> {
        if !self.is_ours() {
            return None;
        }
        let mut at = MAGIC.len() as u64;
        let mut out = vec![];
        while at < self.len {
            let (header, false) = Header::read(&self.read(at as i64, HEADER))? else { return None };
            let end = at + header.size();
            if end > self.len {
                return None;
            }
            let last = self.read((end - HEADER as u64) as i64, HEADER);
            if last != header.write(true) {
                return None;
            }
            out.push(Block { at: at as i64, header });
            at = end;
        }
        Some(out)
    }

    /// Look for blocks everywhere, for files that are damaged.
    pub fn search(&self) -> Vec<Block> {
        const STEP: usize = 1 << 22;
        let find = memmem::Finder::new(&MARK);
        let mut seen = HashSet::new();
        let mut out = vec![];
        let mut at = 0;
        while at < self.len {
            // Overlap, so that no header is cut in two.
            let part = self.read(at as i64, STEP + HEADER);
            for i in find.find_iter(&part).filter(|i| *i < STEP) {
                let Some((header, last)) = Header::read(&part[i..]) else { continue };
                let here = at as i64 + i as i64;
                let start = if last { here + HEADER as i64 - header.size() as i64 } else { here };
                if seen.insert((start, header.hash, header.save)) {
                    out.push(Block { at: start, header });
                }
            }
            at += STEP as u64;
        }
        out
    }

    /// Put contents together from every block that should hold them.
    pub fn contents(&self, blocks: &[Block]) -> Option<Contents> {
        let first = &blocks.first()?.header;
        let (piece, pieces) = (first.piece as usize, first.pieces());
        let same = |b: &&Block| {
            let h = &b.header;
            (h.hash, h.len, h.piece, h.spares) == (first.hash, first.len, first.piece, first.spares)
        };
        let len = usize::try_from(first.len).ok()?;
        // What cannot be in this file must not be made room for.
        if first.len > self.len.saturating_mul(2) {
            return None;
        }
        let mut bytes = vec![0; pieces * piece];
        let mut have = vec![false; pieces];
        let mut spares: Vec<Option<Vec<u8>>> = vec![None; first.spares as usize];
        let mut untouched = true;
        for b in blocks.iter().filter(same) {
            let h = &b.header;
            let size = h.table() as usize;
            let data = b.at + HEADER as i64 + size as i64;
            let after = data + (h.all_pieces() * piece) as i64;
            let raw = self.read(data, pieces * piece);
            let table = |at| {
                let t = self.read(at, size);
                let (sums, own) = t.split_at(size - 4);
                let sound = crc32fast::hash(sums).to_le_bytes() == own;
                sound.then(|| sums.chunks_exact(4).map(|c| c.to_vec()).collect::<Vec<_>>())
            };
            let tables = [table(b.at + HEADER as i64), table(after)];
            untouched &= tables.iter().all(Option::is_some);
            let Some(sums) = tables.into_iter().flatten().next() else {
                // Without checksums, all of it is right or none of it can be trusted.
                if hash(&raw[..len]) == h.hash {
                    bytes.copy_from_slice(&raw);
                    have.fill(true);
                } else if !have.contains(&true) {
                    bytes.copy_from_slice(&raw);
                }
                continue;
            };
            let good = |p: &[u8], i: usize| crc32fast::hash(p).to_le_bytes()[..] == sums[i][..];
            for (i, p) in raw.chunks_exact(piece).enumerate() {
                if good(p, i) {
                    bytes[i * piece..][..piece].copy_from_slice(p);
                    have[i] = true;
                } else {
                    untouched = false;
                    if !have[i] {
                        bytes[i * piece..][..piece].copy_from_slice(p);
                    }
                }
            }
            for (i, s) in spares.iter_mut().enumerate() {
                let p = self.read(data + ((pieces + i) * piece) as i64, piece);
                if good(&p, pieces + i) {
                    *s = Some(p);
                } else {
                    untouched = false;
                }
            }
        }
        let gone = have.iter().filter(|h| !**h).count();
        let spare = spares.iter().flatten().count();
        if gone > 0 && gone <= spare {
            mend(&mut bytes, &have, &spares, piece)?;
        }
        bytes.truncate(len);
        // Checksums can agree by chance; this cannot.
        let complete = (gone == 0 && untouched) || hash(&bytes) == first.hash;
        Some(Contents { bytes, complete, untouched: untouched && complete })
    }

    /// Tells one state of a file from another without reading all of it.
    pub fn print(&self) -> u64 {
        let mut b = self.len.to_le_bytes().to_vec();
        b.extend(self.read(self.len as i64 - HEADER as i64, HEADER));
        crate::disk::fingerprint(&b)
    }

    pub fn size(&self) -> u64 {
        self.len
    }
}

fn mend(bytes: &mut [u8], have: &[bool], spares: &[Option<Vec<u8>>], piece: usize) -> Option<()> {
    let mut d = ReedSolomonDecoder::new(have.len(), spares.len(), piece).ok()?;
    for (i, _) in have.iter().enumerate().filter(|(_, h)| **h) {
        d.add_original_shard(i, &bytes[i * piece..][..piece]).ok()?;
    }
    for (i, s) in spares.iter().enumerate() {
        if let Some(s) = s {
            d.add_recovery_shard(i, s).ok()?;
        }
    }
    let made = d.decode().ok()?;
    for (i, p) in made.restored_original_iter() {
        bytes[i * piece..][..piece].copy_from_slice(p);
    }
    Some(())
}
