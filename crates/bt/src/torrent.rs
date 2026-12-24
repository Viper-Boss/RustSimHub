// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    bencode::{decode, dict, Value},
    sha1, Error, Hash,
};
use std::{fs::File, io, os::unix::fs::FileExt};

/// Fixed, so every holder of a package derives the same info hash from the
/// file alone and no `.torrent` has to be distributed.
pub const PIECE: usize = 256 << 10;
pub const BLOCK: usize = 16 << 10;
pub const MAX_LENGTH: u64 = 96 << 20;
pub(crate) const MAX_INFO: usize = 64 << 10;

/// Random access to a package. A finished package can be spread over several files.
pub trait Storage: Send + Sync {
    fn read_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()>;
    fn write_at(&self, _bytes: &[u8], _at: u64) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Storage for File {
    fn read_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()> {
        self.read_exact_at(bytes, at)
    }
    fn write_at(&self, bytes: &[u8], at: u64) -> io::Result<()> {
        self.write_all_at(bytes, at)
    }
}

/// A single-file torrent; `raw` is the exact encoded info dictionary.
#[derive(Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub length: u64,
    pub pieces: Vec<Hash>,
    pub raw: Vec<u8>,
}

fn safe_name(name: &str) -> bool {
    (1..=127).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

impl Info {
    pub fn build(name: &str, length: u64, file: &dyn Storage) -> Result<Self, Error> {
        if !safe_name(name) || length == 0 || length > MAX_LENGTH {
            return Err(Error::Invalid);
        }
        let mut buffer = vec![0; PIECE];
        let mut pieces = Vec::new();
        let mut at = 0;
        while at < length {
            let size = (length - at).min(PIECE as u64) as usize;
            file.read_at(&mut buffer[..size], at)
                .map_err(|_| Error::Storage)?;
            pieces.push(sha1(&buffer[..size]));
            at += size as u64;
        }
        let raw = Value::from(dict([
            ("length", (length as i64).into()),
            ("name", name.into()),
            ("piece length", (PIECE as i64).into()),
            ("pieces", pieces.concat().as_slice().into()),
        ]))
        .encode();
        Ok(Self {
            name: name.into(),
            length,
            pieces,
            raw,
        })
    }

    /// Accepts only the shape produced by `build`.
    pub(crate) fn parse(raw: &[u8], want: &Hash) -> Option<Self> {
        if raw.is_empty() || raw.len() > MAX_INFO || sha1(raw) != *want {
            return None;
        }
        let value = decode(raw)?;
        let name = std::str::from_utf8(value.bytes("name")?).ok()?;
        let length = u64::try_from(value.int("length")?).ok()?;
        let pieces = value.bytes("pieces")?;
        let exact = matches!(&value, Value::Dict(entries) if entries.len() == 4);
        if !exact
            || !safe_name(name)
            || length == 0
            || length > MAX_LENGTH
            || value.int("piece length")? != PIECE as i64
            || pieces.len() as u64 != length.div_ceil(PIECE as u64) * 20
        {
            return None;
        }
        Some(Self {
            name: name.into(),
            length,
            pieces: pieces.as_chunks::<20>().0.to_vec(),
            raw: raw.into(),
        })
    }

    pub fn hash(&self) -> Hash {
        sha1(&self.raw)
    }

    pub(crate) fn piece_size(&self, index: usize) -> usize {
        (self.length - (index * PIECE) as u64).min(PIECE as u64) as usize
    }
}
