//! Reading assets out of an open pack: whole, with their dependencies, or
//! a chunk at a time; and checking a whole pack.

use std::io::{self, Read, Seek};

use super::{read_at, Pack};
use crate::error::PackError;
use crate::format::HEADER_LEN;
use crate::graph;
use crate::hash::Sha256;

/// An asset being read chunk by chunk. Memory in use is one chunk, however
/// long the asset.
///
/// Use it either through [next_chunk](Self::next_chunk) or as a
/// [std::io::Read], not both at once. Each chunk is checked against its
/// name as it is read, and the asset as a whole against its hash once the
/// last chunk is out: that final check is why the end of the stream can be
/// an error. After any error the stream gives only
/// [PackError::StreamFailed].
pub struct AssetReader<'a, R> {
    pack: &'a mut Pack<R>,
    asset: usize,
    /// How many of the asset's chunks have been read.
    next: usize,
    stored: Vec<u8>,
    raw: Vec<u8>,
    /// For [Read]: how much of `raw` has been handed out.
    taken: usize,
    /// The hash of the asset so far; `None` once it has been checked.
    hasher: Option<Sha256>,
    failed: bool,
}

impl<R: Read + Seek> AssetReader<'_, R> {
    /// The asset's length in bytes.
    pub fn len(&self) -> u64 {
        self.pack.assets[self.asset].len
    }

    /// Whether the asset is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The asset's next chunk, or `None` after the last. The slice is valid
    /// until the next call.
    pub fn next_chunk(&mut self) -> Result<Option<&[u8]>, PackError> {
        match self.advance() {
            Ok(true) => Ok(Some(&self.raw)),
            Ok(false) => Ok(None),
            Err(e) => {
                self.failed = true;
                Err(e)
            }
        }
    }

    /// Decodes the next chunk into `self.raw`; `false` at the end.
    fn advance(&mut self) -> Result<bool, PackError> {
        let entry = &self.pack.assets[self.asset];
        if self.failed {
            return Err(PackError::StreamFailed {
                path: entry.path.clone(),
            });
        }
        let Some(&chunk) = entry.chunks.get(self.next) else {
            self.raw.clear();
            if let Some(hasher) = self.hasher.take()
                && hasher.finish() != entry.hash
            {
                return Err(PackError::AssetHashMismatch {
                    path: entry.path.clone(),
                });
            }
            return Ok(false);
        };
        self.pack
            .read_chunk_into(chunk, &mut self.stored, &mut self.raw)?;
        if let Some(hasher) = &mut self.hasher {
            hasher.update(&self.raw);
        }
        self.next += 1;
        Ok(true)
    }
}

impl<R: Read + Seek> Read for AssetReader<'_, R> {
    /// Hands out the asset's bytes in order. A [PackError] arrives as an
    /// [io::Error] of kind `InvalidData` wrapping it (or as the reader's
    /// own error, if that is what failed).
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // A chunk is never empty, so this loop turns at most twice.
        while self.taken == self.raw.len() {
            self.taken = 0;
            match self.next_chunk() {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(0),
                Err(PackError::Io(e)) => return Err(e),
                Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
            }
        }
        let n = buf.len().min(self.raw.len() - self.taken);
        buf[..n].copy_from_slice(&self.raw[self.taken..self.taken + n]);
        self.taken += n;
        Ok(n)
    }
}

impl<R: Read + Seek> Pack<R> {
    /// Starts reading the asset at `path` a chunk at a time.
    pub fn stream(&mut self, path: &str) -> Result<AssetReader<'_, R>, PackError> {
        let number = self.number(path)?;
        Ok(self.stream_number(number))
    }

    fn stream_number(&mut self, number: u32) -> AssetReader<'_, R> {
        AssetReader {
            pack: self,
            asset: number as usize,
            next: 0,
            stored: Vec::new(),
            raw: Vec::new(),
            taken: 0,
            hasher: Some(Sha256::new()),
            failed: false,
        }
    }

    /// The whole asset at `path`, every chunk and the asset itself checked
    /// against their hashes.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>, PackError> {
        let number = self.number(path)?;
        self.read_number(number)
    }

    fn read_number(&mut self, number: u32) -> Result<Vec<u8>, PackError> {
        let entry = &self.assets[number as usize];
        if entry.len > self.limits.max_asset_len {
            return Err(PackError::AssetTooLarge {
                path: entry.path.clone(),
                len: entry.len,
                limit: self.limits.max_asset_len,
            });
        }
        // Grown as chunks really decode, not reserved on the index's word.
        let mut out = Vec::new();
        let mut stream = self.stream_number(number);
        while let Some(chunk) = stream.next_chunk()? {
            out.extend_from_slice(chunk);
        }
        Ok(out)
    }

    /// The asset at `path` with everything it depends on, directly or not,
    /// as (path, bytes) pairs in the order of [closure](Self::closure):
    /// dependencies first, `path` last.
    pub fn read_with_dependencies(
        &mut self,
        path: &str,
    ) -> Result<Vec<(String, Vec<u8>)>, PackError> {
        let root = self.number(path)?;
        let order = graph::closure(&self.graph, root);
        // Refuse before reading anything if the index says it is too much.
        let mut total = 0u64;
        for &node in &order {
            total = total.saturating_add(self.assets[node as usize].len);
        }
        if total > self.limits.max_closure_len {
            return Err(PackError::ClosureTooLarge {
                path: path.to_owned(),
                len: total,
                limit: self.limits.max_closure_len,
            });
        }
        let mut out = Vec::with_capacity(order.len());
        for node in order {
            let bytes = self.read_number(node)?;
            out.push((self.assets[node as usize].path.clone(), bytes));
        }
        Ok(out)
    }

    /// Checks everything opening did not: every chunk decodes to its
    /// declared length and hashes to its name, every asset hashes to the
    /// digest in the index, and every byte that belongs to nothing is zero.
    ///
    /// The work is in proportion to the file plus the assets' declared
    /// lengths, and memory is one chunk however long an asset is, so
    /// [Limits::max_asset_len](super::Limits) does not apply. What does is
    /// [Limits::max_verify_len](super::Limits): if the assets together
    /// declare more than that, this is [PackError::TotalTooLarge] before
    /// anything is read, rather than hours of hashing, since a few bytes
    /// of index can declare an asset of any length by naming one chunk
    /// repeatedly.
    pub fn verify(&mut self) -> Result<(), PackError> {
        let total = self.total_len();
        if total > self.limits.max_verify_len {
            return Err(PackError::TotalTooLarge {
                len: total,
                limit: self.limits.max_verify_len,
            });
        }
        // Padding: the gaps between the parts, which are in file order.
        let chunk_table_end = self.header.chunk_table_offset
            + self.chunks.len() as u64 * crate::format::CHUNK_ENTRY_LEN as u64;
        self.expect_zeros(HEADER_LEN as u64, self.header.chunk_table_offset)?;
        self.expect_zeros(chunk_table_end, self.header.asset_table_offset)?;
        let mut end = self.header.asset_table_offset + self.header.asset_table_len;
        let (mut stored, mut raw) = (Vec::new(), Vec::new());
        for chunk in 0..self.chunks.len() {
            let entry = self.chunks[chunk];
            self.expect_zeros(end, entry.offset)?;
            end = entry.offset + u64::from(entry.stored_len);
            self.read_chunk_into(chunk as u32, &mut stored, &mut raw)?;
        }
        self.expect_zeros(end, self.header.file_len)?;

        for number in 0..self.assets.len() {
            let mut stream = self.stream_number(number as u32);
            while stream.next_chunk()?.is_some() {}
        }
        Ok(())
    }

    /// The declared lengths of all assets added up: what reading every one
    /// of them would decode. Saturates, since a hostile index can declare
    /// more than a u64 holds.
    pub fn total_len(&self) -> u64 {
        self.assets
            .iter()
            .fold(0u64, |sum, asset| sum.saturating_add(asset.len))
    }

    /// Checks that the bytes from `from` up to `to` are all zero.
    fn expect_zeros(&mut self, from: u64, to: u64) -> Result<(), PackError> {
        let mut block = [0u8; 4096];
        let mut at = from;
        while at < to {
            let n = (to - at).min(block.len() as u64) as usize;
            read_at(&mut self.reader, at, &mut block[..n], self.header.file_len)?;
            if let Some(bad) = block[..n].iter().position(|&byte| byte != 0) {
                return Err(PackError::NonZeroPadding {
                    offset: at + bad as u64,
                });
            }
            at += n as u64;
        }
        Ok(())
    }
}
