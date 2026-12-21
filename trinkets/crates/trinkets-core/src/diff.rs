// SPDX-License-Identifier: GPL-3.0-or-later
//! Binary buffer model, checksums, and fast byte-by-byte diffing.

use std::path::PathBuf;

use sha2::{Digest, Sha256};

/// In-memory binary image loaded from a file or read from a chip.
#[derive(Debug, Clone)]
pub struct BinaryBuffer {
    pub label: String,
    pub path: Option<PathBuf>,
    pub data: Vec<u8>,
    pub modified: bool,
}

impl BinaryBuffer {
    pub fn empty(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            path: None,
            data: Vec::new(),
            modified: false,
        }
    }

    pub fn new_filled(label: impl Into<String>, size: usize, fill: u8) -> Self {
        Self {
            label: label.into(),
            path: None,
            data: vec![fill; size],
            modified: false,
        }
    }

    pub fn from_bytes(label: impl Into<String>, path: Option<PathBuf>, data: Vec<u8>) -> Self {
        Self {
            label: label.into(),
            path,
            data,
            modified: false,
        }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn crc32(&self) -> u32 {
        crc32fast::hash(&self.data)
    }

    pub fn sha256_hex(&self) -> String {
        let mut h = Sha256::new();
        h.update(&self.data);
        let digest = h.finalize();
        let mut out = String::with_capacity(64);
        for b in digest {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    pub fn first_non_blank(&self, blank: u8) -> Option<(usize, u8)> {
        self.data
            .iter()
            .enumerate()
            .find(|&(_, &b)| b != blank)
            .map(|(i, &b)| (i, b))
    }
}

/// A contiguous run of differing byte offsets `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffRange {
    pub start: usize,
    pub end: usize,
}

/// Summary of differences between Buffer A and Buffer B.
#[derive(Debug, Clone, Default)]
pub struct DiffSummary {
    pub len_a: usize,
    pub len_b: usize,
    pub max_len: usize,
    pub diff_bytes: usize,
    /// Contiguous differing ranges for fast Prev/Next diff navigation.
    pub ranges: Vec<DiffRange>,
}

impl DiffSummary {
    pub fn is_identical(&self) -> bool {
        self.diff_bytes == 0 && self.len_a == self.len_b
    }

    /// Find the next diff range start strictly after `offset` (wrapping around).
    pub fn next_diff_after(&self, offset: usize) -> Option<usize> {
        if self.ranges.is_empty() {
            return None;
        }
        if let Some(r) = self.ranges.iter().find(|r| r.start > offset) {
            Some(r.start)
        } else {
            Some(self.ranges[0].start)
        }
    }

    /// Find the previous diff range start strictly before `offset` (wrapping around).
    pub fn prev_diff_before(&self, offset: usize) -> Option<usize> {
        if self.ranges.is_empty() {
            return None;
        }
        if let Some(r) = self.ranges.iter().rev().find(|r| r.start < offset) {
            Some(r.start)
        } else {
            Some(self.ranges[self.ranges.len() - 1].start)
        }
    }
}

/// Compute byte-by-byte differences between `a` and `b`.
/// Bytes beyond the shorter buffer's length count as differences.
pub fn compute_diff(a: &[u8], b: &[u8]) -> DiffSummary {
    let min_len = a.len().min(b.len());
    let max_len = a.len().max(b.len());
    let mut diff_bytes = 0usize;
    let mut ranges = Vec::new();
    let mut in_diff: Option<usize> = None;

    for i in 0..min_len {
        if a[i] != b[i] {
            diff_bytes += 1;
            if in_diff.is_none() {
                in_diff = Some(i);
            }
        } else if let Some(start) = in_diff.take() {
            ranges.push(DiffRange { start, end: i });
        }
    }

    if max_len > min_len {
        diff_bytes += max_len - min_len;
        let start = in_diff.take().unwrap_or(min_len);
        ranges.push(DiffRange {
            start,
            end: max_len,
        });
    } else if let Some(start) = in_diff.take() {
        ranges.push(DiffRange {
            start,
            end: min_len,
        });
    }

    DiffSummary {
        len_a: a.len(),
        len_b: b.len(),
        max_len,
        diff_bytes,
        ranges,
    }
}

/// Check whether byte `offset` differs between `a` and `b`.
#[inline]
pub fn byte_differs(a: &[u8], b: &[u8], offset: usize) -> bool {
    a.get(offset) != b.get(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_identical_and_ranges() {
        let a = vec![0x10, 0x20, 0x30, 0x40, 0x50];
        assert!(compute_diff(&a, &a).is_identical());

        let b = vec![0x10, 0x21, 0x31, 0x40, 0x50, 0xff, 0xfe];
        let d = compute_diff(&a, &b);
        assert_eq!(d.diff_bytes, 4);
        assert_eq!(
            d.ranges,
            vec![
                DiffRange { start: 1, end: 3 },
                DiffRange { start: 5, end: 7 },
            ]
        );
        assert_eq!(d.next_diff_after(0), Some(1));
        assert_eq!(d.next_diff_after(1), Some(5));
        assert_eq!(d.next_diff_after(5), Some(1));
        assert_eq!(d.prev_diff_before(5), Some(1));
        assert_eq!(d.prev_diff_before(1), Some(5));
    }

    #[test]
    fn buffer_hashes() {
        let buf = BinaryBuffer::from_bytes("test", None, b"123456789".to_vec());
        assert_eq!(buf.crc32(), 0xcbf4_3926);
        assert_eq!(buf.sha256_hex().len(), 64);
    }
}
