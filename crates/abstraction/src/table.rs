//! Bucket tables: file format, checks on loading, and lookup.
//!
//! Little-endian file: an 80-byte header, then one byte (bucket) per class in
//! index order.
//!
//! | bytes | field |
//! | --- | --- |
//! | 0..8 | `PZABSTR\0` |
//! | 8..12 | format version |
//! | 12..16 | street, 1..=3 |
//! | 16..20 | buckets |
//! | 20..24 | classes |
//! | 24..32 | seed |
//! | 32..36 | feature kind |
//! | 36..40 | feature dimension |
//! | 40..48 | training points |
//! | 48..52 | iteration limit |
//! | 52..56 | iterations done |
//! | 56..64 | final k-means objective, f64 |
//! | 64..72 | reserved, 0 |
//! | 72..80 | checksum of everything else |

use crate::index::{card_bit, indexer, mask_of, SIZES};
use pz_engine::{Card, Street};
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"PZABSTR\0";
/// Raise this when the file layout or the algorithm changes.
pub const VERSION: u32 = 1;
const HEADER: usize = 80;
/// Feature kinds by street: river strength quantiles on flop and turn; on the
/// river 2 is equity against eight opponent groups only (the first version) and
/// 3 adds strength on this board (see [`crate::builder::river_feature`]).
pub const FEATURES: [&[u32]; 4] = [&[], &[1], &[1], &[2, 3]];

#[derive(Clone, Debug, PartialEq)]
pub struct TableMeta {
    pub street: Street,
    pub buckets: u32,
    pub seed: u64,
    /// See [`FEATURES`].
    pub feature: u32,
    pub dim: u32,
    pub points: u64,
    pub max_iter: u32,
    pub iterations: u32,
    pub objective: f64,
}

#[derive(Debug)]
pub enum TableError {
    Io(io::Error),
    NotATable,
    Version(u32),
    WrongLength {
        expected: u64,
        found: u64,
    },
    Checksum,
    BadHeader(&'static str),
    BadBucket,
    /// The tables of the set were not built together.
    MixedSet(&'static str),
    /// The set is not the one that is asked for.
    OtherSet {
        expected: u64,
        found: u64,
    },
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TableError::Io(e) => write!(f, "{e}"),
            TableError::NotATable => write!(f, "not a bucket table"),
            TableError::Version(v) => write!(f, "format version {v}, expected {VERSION}"),
            TableError::WrongLength { expected, found } => {
                write!(f, "{found} bytes instead of {expected}")
            }
            TableError::Checksum => write!(f, "checksum mismatch: the file is damaged"),
            TableError::BadHeader(s) => write!(f, "bad header: {s}"),
            TableError::BadBucket => write!(f, "bucket number out of range"),
            TableError::MixedSet(s) => write!(f, "tables of different builds: {s} differs"),
            TableError::OtherSet { expected, found } => {
                write!(f, "bucket tables {found:016x} instead of {expected:016x}")
            }
        }
    }
}

impl std::error::Error for TableError {}

impl From<io::Error> for TableError {
    fn from(e: io::Error) -> Self {
        TableError::Io(e)
    }
}

/// 64-bit checksum over 8-byte words. Each step is a bijection of the running
/// value, so a change confined to one word is always noticed; other damage is
/// missed with probability about 2^-64. Not a protection against forgery.
fn checksum(parts: [&[u8]; 2]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let mut step = |w: u64| {
        h = (h ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 32;
    };
    for p in parts {
        step(p.len() as u64);
        for c in p.chunks(8) {
            let mut w = [0; 8];
            w[..c.len()].copy_from_slice(c);
            step(u64::from_le_bytes(w));
        }
    }
    h
}

pub struct Table {
    meta: TableMeta,
    data: Vec<u8>,
    /// The checksum of the file, header included.
    sum: u64,
}

impl Table {
    /// Panics if the data does not fit the street or the bucket count.
    pub fn new(meta: TableMeta, data: Vec<u8>) -> Table {
        assert_eq!(data.len(), SIZES[meta.street as usize] as usize);
        assert!(data.iter().all(|&b| (b as u32) < meta.buckets));
        let mut t = Table { meta, data, sum: 0 };
        t.sum = checksum([&t.header(), &t.data]);
        t
    }

    pub fn meta(&self) -> &TableMeta {
        &self.meta
    }

    #[inline]
    pub fn get(&self, index: u32) -> u8 {
        self.data[index as usize]
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The header without the checksum.
    fn header(&self) -> [u8; HEADER - 8] {
        let m = &self.meta;
        let mut h = Vec::with_capacity(HEADER);
        h.extend(MAGIC);
        for x in [VERSION, m.street as u32, m.buckets, self.data.len() as u32] {
            h.extend(x.to_le_bytes());
        }
        h.extend(m.seed.to_le_bytes());
        h.extend(m.feature.to_le_bytes());
        h.extend(m.dim.to_le_bytes());
        h.extend(m.points.to_le_bytes());
        h.extend(m.max_iter.to_le_bytes());
        h.extend(m.iterations.to_le_bytes());
        h.extend(m.objective.to_le_bytes());
        h.extend([0; 8]);
        h.try_into().unwrap()
    }

    /// Writes a temporary file next to `path` and renames it, so that an
    /// interrupted run never leaves half a table under the final name.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&self.header())?;
        f.write_all(&self.sum.to_le_bytes())?;
        f.write_all(&self.data)?;
        f.sync_all()?;
        std::fs::rename(tmp, path)
    }

    pub fn load(path: &Path) -> Result<Table, TableError> {
        let mut f = std::fs::File::open(path)?;
        let found = f.metadata()?.len();
        let mut h = [0u8; HEADER];
        if found < HEADER as u64 {
            return Err(TableError::NotATable);
        }
        f.read_exact(&mut h)?;
        if &h[..8] != MAGIC {
            return Err(TableError::NotATable);
        }
        let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().unwrap());
        if u32_at(8) != VERSION {
            return Err(TableError::Version(u32_at(8)));
        }
        let street = match u32_at(12) {
            1 => Street::Flop,
            2 => Street::Turn,
            3 => Street::River,
            _ => return Err(TableError::BadHeader("street")),
        };
        let classes = u32_at(20);
        if classes != SIZES[street as usize] {
            return Err(TableError::BadHeader("number of classes"));
        }
        // Checked before allocating, so a damaged length cannot ask for memory.
        let expected = HEADER as u64 + classes as u64;
        if found != expected {
            return Err(TableError::WrongLength { expected, found });
        }
        let mut data = vec![0u8; classes as usize];
        f.read_exact(&mut data)?;
        let sum = u64_at(72);
        if checksum([&h[..72], &data]) != sum {
            return Err(TableError::Checksum);
        }
        let buckets = u32_at(16);
        if !(1..=255).contains(&buckets) {
            return Err(TableError::BadHeader("number of buckets"));
        }
        if data.iter().any(|&b| b as u32 >= buckets) {
            return Err(TableError::BadBucket);
        }
        if !FEATURES[street as usize].contains(&u32_at(32)) {
            return Err(TableError::BadHeader("feature kind"));
        }
        let meta = TableMeta {
            street,
            buckets,
            seed: u64_at(24),
            feature: u32_at(32),
            dim: u32_at(36),
            points: u64_at(40),
            max_iter: u32_at(48),
            iterations: u32_at(52),
            objective: f64::from_bits(u64_at(56)),
        };
        Ok(Table { meta, data, sum })
    }
}

pub fn file_name(street: Street) -> &'static str {
    match street {
        Street::Preflop => unreachable!("preflop needs no table"),
        Street::Flop => "flop.pzab",
        Street::Turn => "turn.pzab",
        Street::River => "river.pzab",
    }
}

/// The card abstraction: 169 classes before the flop and a table per later
/// street. Read-only, so threads can share it by reference.
pub struct CardAbstraction {
    tables: [Table; 3],
}

impl CardAbstraction {
    /// Tables in the order flop, turn, river, all from one build: the same seed,
    /// number of buckets and iteration limit.
    pub fn new(tables: [Table; 3]) -> Result<CardAbstraction, TableError> {
        let order = [Street::Flop, Street::Turn, Street::River];
        if tables.iter().zip(order).any(|(t, s)| t.meta.street != s) {
            return Err(TableError::BadHeader("tables of the wrong streets"));
        }
        let first = &tables[0].meta;
        for t in &tables[1..] {
            for (same, what) in [
                (t.meta.seed == first.seed, "seed"),
                (t.meta.buckets == first.buckets, "number of buckets"),
                (t.meta.max_iter == first.max_iter, "iteration limit"),
            ] {
                if !same {
                    return Err(TableError::MixedSet(what));
                }
            }
        }
        Ok(CardAbstraction { tables })
    }

    pub fn load(dir: &Path) -> Result<CardAbstraction, (PathBuf, TableError)> {
        let get = |s| {
            let p = dir.join(file_name(s));
            Table::load(&p).map_err(|e| (p, e))
        };
        let t = [get(Street::Flop)?, get(Street::Turn)?, get(Street::River)?];
        CardAbstraction::new(t).map_err(|e| (dir.to_path_buf(), e))
    }

    /// Identifies the exact set of tables. A strategy is a list of numbers per
    /// bucket, so it is meaningless with any other set: save this number with
    /// the strategy and call [`CardAbstraction::check`] when loading it.
    pub fn fingerprint(&self) -> u64 {
        let sums: Vec<u8> = self
            .tables
            .iter()
            .flat_map(|t| t.sum.to_le_bytes())
            .collect();
        checksum([b"PZ-SET", &sums])
    }

    pub fn check(&self, expected: u64) -> Result<(), TableError> {
        let found = self.fingerprint();
        if found == expected {
            Ok(())
        } else {
            Err(TableError::OtherSet { expected, found })
        }
    }

    pub fn buckets(&self, street: Street) -> usize {
        match street {
            Street::Preflop => 169,
            s => self.tables[s as usize - 1].meta.buckets as usize,
        }
    }

    pub fn table(&self, street: Street) -> Option<&Table> {
        (street as usize).checked_sub(1).map(|i| &self.tables[i])
    }

    /// Bucket of a hand. `board` must hold at least as many cards as the street
    /// shows; later cards are ignored, so a full deal can be passed.
    #[inline]
    pub fn bucket(&self, street: Street, hole: [Card; 2], board: &[Card]) -> u16 {
        let h = card_bit(hole[0]) | card_bit(hole[1]);
        self.bucket_masks(street, h, mask_of(&board[..street.board_len()]))
    }

    /// Same from card masks; `board` must have exactly the cards of the street.
    #[inline]
    pub fn bucket_masks(&self, street: Street, hole: u64, board: u64) -> u16 {
        debug_assert_eq!(board.count_ones() as usize, street.board_len());
        let i = indexer().index_masks(hole, board);
        match street {
            Street::Preflop => i as u16,
            s => self.tables[s as usize - 1].get(i) as u16,
        }
    }

    /// Memory of the tables in bytes.
    pub fn bytes(&self) -> usize {
        self.tables.iter().map(|t| t.data.len()).sum()
    }
}
