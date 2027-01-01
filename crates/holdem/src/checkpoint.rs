//! Checkpoint file.
//!
//! `PZHOLDEM`, format version (u32), header length (u32), header as `key=value`
//! lines, regrets, average strategy, checksum (u64) of all bytes before it.
//! Numbers are little-endian, a table is 8-byte floats.
//!
//! The state of the random generator is `seed` and `t`, see
//! [`crate::trainer`].

use crate::cards::Cards;
use crate::setup::Setup;
use crate::table::{Layout, Table};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"PZHOLDEM";
/// Raise this when the format or the meaning of the numbers changes.
/// Version 1 kept 4-byte floats after the flop came.
pub const VERSION: u32 = 2;
const MAX_HEADER: u32 = 1 << 16;

/// Hash of the sources that decide what the numbers become. There may be no
/// commit to name, and this also notices local changes.
pub const CODE: u64 = {
    let parts: [&[u8]; 6] = [
        include_bytes!("trainer.rs"),
        include_bytes!("tree.rs"),
        include_bytes!("table.rs"),
        include_bytes!("cards.rs"),
        include_bytes!("setup.rs"),
        include_bytes!("checkpoint.rs"),
    ];
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let mut i = 0;
    while i < parts.len() {
        let mut j = 0;
        while j < parts[i].len() {
            // Line ends may differ between systems.
            if parts[i][j] != b'\r' {
                h = (h ^ parts[i][j] as u64).wrapping_mul(0x100_0000_01B3);
            }
            j += 1;
        }
        i += 1;
    }
    h
};

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub setup: Setup,
    pub seed: u64,
    pub t: u64,
    pub nodes: u64,
    pub seconds: f64,
    /// Fingerprints of the betting tree and of the bucket tables.
    pub tree: u64,
    pub cards: u64,
    pub cells: [usize; 4],
    /// [`CODE`] of the program that wrote the file.
    pub code: u64,
}

#[derive(Debug)]
pub enum CheckpointError {
    Io(io::Error),
    NotACheckpoint,
    Version(u32),
    Header(String),
    WrongLength { expected: u64, found: u64 },
    Checksum,
    OtherTree { expected: u64, found: u64 },
    OtherCards { expected: u64, found: u64 },
}

impl fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use CheckpointError::*;
        match self {
            Io(e) => write!(f, "{e}"),
            NotACheckpoint => write!(f, "not a training checkpoint"),
            Version(1) => write!(
                f,
                "format version 1: its 4-byte numbers lose precision in long training, \
                 so it cannot be continued; start a new file"
            ),
            Version(v) => write!(f, "format version {v}, expected {VERSION}"),
            Header(s) => write!(f, "bad header: {s}"),
            WrongLength { expected, found } => write!(f, "{found} bytes instead of {expected}"),
            Checksum => write!(f, "checksum mismatch: the file is damaged"),
            OtherTree { expected, found } => write!(
                f,
                "trained on betting tree {expected:016x}, this program builds {found:016x}"
            ),
            OtherCards { expected, found } => write!(
                f,
                "trained on bucket tables {expected:016x}, these are {found:016x}"
            ),
        }
    }
}

impl std::error::Error for CheckpointError {}

impl From<io::Error> for CheckpointError {
    fn from(e: io::Error) -> Self {
        CheckpointError::Io(e)
    }
}

impl Header {
    fn text(&self) -> String {
        let (s, c) = (&self.setup, self.cells);
        format!(
            "stack={}\nsmall_blind={}\nbig_blind={}\nmenu={}\nseed={}\nt={}\nnodes={}\n\
             seconds={}\ntree={}\ncards={}\ncells={},{},{},{}\ncode={}\n",
            s.stack,
            s.small_blind,
            s.big_blind,
            s.menu,
            self.seed,
            self.t,
            self.nodes,
            self.seconds,
            self.tree,
            self.cards,
            c[0],
            c[1],
            c[2],
            c[3],
            self.code,
        )
    }

    fn parse(text: &str) -> Result<Header, String> {
        fn get<T: std::str::FromStr>(text: &str, key: &str) -> Result<T, String> {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .and_then(|v| v.parse().ok())
                .ok_or(format!("{key} is missing or wrong"))
        }
        let cells: String = get(text, "cells")?;
        let cells: Vec<usize> = cells.split(',').filter_map(|x| x.parse().ok()).collect();
        Ok(Header {
            setup: Setup {
                stack: get(text, "stack")?,
                small_blind: get(text, "small_blind")?,
                big_blind: get(text, "big_blind")?,
                menu: get(text, "menu")?,
            },
            seed: get(text, "seed")?,
            t: get(text, "t")?,
            nodes: get(text, "nodes")?,
            seconds: get(text, "seconds")?,
            tree: get(text, "tree")?,
            cards: get(text, "cards")?,
            cells: cells.try_into().map_err(|_| "cells is wrong")?,
            code: get(text, "code")?,
        })
    }
}

/// Running checksum over 8-byte words, each step a bijection of the state, so a
/// change confined to one word is always noticed. Pieces must be multiples of 8
/// bytes, except the last. Protects from damage, not from forgery.
struct Sum(u64);

impl Sum {
    fn new() -> Sum {
        Sum(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        let mut step = |w: u64| {
            self.0 = (self.0 ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            self.0 ^= self.0 >> 32;
        };
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            step(u64::from_le_bytes(*w));
        }
        if !rest.is_empty() {
            let mut w = [0; 8];
            w[..rest.len()].copy_from_slice(rest);
            step(u64::from_le_bytes(w));
        }
        step(bytes.len() as u64);
    }
}

/// `path` with something added to the file name.
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    path.with_file_name(name)
}

/// Writes a temporary file next to `path`, flushes it to the disk and renames
/// it: a crash leaves either the old checkpoint or the new one. After an error
/// the old one is untouched and the temporary file is removed.
pub fn save(path: &Path, header: &Header, tables: [&Table; 2]) -> Result<(), CheckpointError> {
    let tmp = beside(path, ".tmp");
    let done = write(&tmp, header, tables).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    // Makes the rename itself durable; not every system can open a folder.
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Ok(d) = File::open(dir.unwrap_or(Path::new("."))) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// The file is closed on return: Windows may refuse to rename an open one.
fn write(tmp: &Path, header: &Header, tables: [&Table; 2]) -> io::Result<()> {
    let mut file = File::create(tmp)?;
    let mut sum = Sum::new();
    let mut put = |b: &[u8]| {
        sum.add(b);
        file.write_all(b)
    };
    let text = header.text();
    let mut head = MAGIC.to_vec();
    head.extend(VERSION.to_le_bytes());
    head.extend((text.len() as u32).to_le_bytes());
    put(&head)?;
    put(text.as_bytes())?;
    for t in tables {
        t.write(&mut put)?;
    }
    file.write_all(&sum.0.to_le_bytes())?;
    file.sync_all()
}

/// Checks that the disk really has room for `bytes` more, by writing a file of
/// this size and deleting it. The standard library cannot ask the system.
pub fn check_space(path: &Path, bytes: u64) -> io::Result<()> {
    let tmp = beside(path, ".tmp");
    let fill = || {
        let mut file = File::create(&tmp)?;
        // Not zeros: some file systems would store those for free.
        let mut block = vec![0u8; 1 << 20];
        let mut left = bytes;
        let mut x = 1u64;
        while left > 0 {
            for w in block.as_chunks_mut::<8>().0 {
                x = x.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1) ^ x >> 29;
                *w = x.to_le_bytes();
            }
            let n = left.min(block.len() as u64);
            file.write_all(&block[..n as usize])?;
            left -= n;
        }
        file.sync_all()
    };
    let result = fill();
    let _ = std::fs::remove_file(&tmp);
    result
}

struct Reader {
    file: File,
    sum: Sum,
}

impl Reader {
    fn fill(&mut self, b: &mut [u8]) -> io::Result<()> {
        self.file.read_exact(b)?;
        self.sum.add(b);
        Ok(())
    }

    fn open(path: &Path) -> Result<(Reader, Header, u64), CheckpointError> {
        let file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut r = Reader {
            file,
            sum: Sum::new(),
        };
        let mut head = [0; 16];
        if length < 24 {
            return Err(CheckpointError::NotACheckpoint);
        }
        r.fill(&mut head)?;
        if &head[..8] != MAGIC {
            return Err(CheckpointError::NotACheckpoint);
        }
        let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().expect("4 bytes"));
        if word(8) != VERSION {
            return Err(CheckpointError::Version(word(8)));
        }
        let n = word(12);
        if n > MAX_HEADER || n as u64 + 24 > length {
            return Err(CheckpointError::Header("bad length".into()));
        }
        let mut text = vec![0; n as usize];
        r.fill(&mut text)?;
        let text = String::from_utf8(text).map_err(|e| CheckpointError::Header(e.to_string()))?;
        let header = Header::parse(&text).map_err(CheckpointError::Header)?;
        Ok((r, header, length - 24 - n as u64))
    }
}

/// The header alone, without reading or checking the tables.
pub fn peek(path: &Path) -> Result<Header, CheckpointError> {
    Reader::open(path).map(|x| x.1)
}

/// Checks everything and returns regrets and average strategy.
pub fn load<C: Cards>(path: &Path, cards: &C) -> Result<(Header, [Table; 2]), CheckpointError> {
    let (mut r, h, body) = Reader::open(path)?;
    let tree = h.setup.tree().map_err(CheckpointError::Header)?;
    if tree.fingerprint() != h.tree {
        return Err(CheckpointError::OtherTree {
            expected: h.tree,
            found: tree.fingerprint(),
        });
    }
    if cards.fingerprint() != h.cards {
        return Err(CheckpointError::OtherCards {
            expected: h.cards,
            found: cards.fingerprint(),
        });
    }
    let layout = Layout::new(&tree, |s| cards.buckets(s));
    if layout.cells() != h.cells {
        return Err(CheckpointError::Header("table sizes do not fit".into()));
    }
    let expected = 2 * layout.bytes() as u64;
    if body != expected {
        return Err(CheckpointError::WrongLength {
            expected,
            found: body,
        });
    }
    let mut tables = [Table::zeros(&layout), Table::zeros(&layout)];
    for t in &mut tables {
        t.read_from(|b| r.fill(b))?;
    }
    let mut sum = [0; 8];
    r.file.read_exact(&mut sum)?;
    if u64::from_le_bytes(sum) != r.sum.0 {
        return Err(CheckpointError::Checksum);
    }
    Ok((h, tables))
}
