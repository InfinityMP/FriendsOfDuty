//! Checked big-endian reads.

use crate::{Error, Result};

/// The `len` bytes at `off`.
pub fn slice<'a>(b: &'a [u8], off: usize, len: usize, what: &'static str) -> Result<&'a [u8]> {
    off.checked_add(len).and_then(|end| b.get(off..end)).ok_or(Error::Truncated(what))
}

pub fn array<const N: usize>(b: &[u8], off: usize, what: &'static str) -> Result<[u8; N]> {
    let mut out = [0; N];
    out.copy_from_slice(slice(b, off, N, what)?);
    Ok(out)
}

pub fn u16(b: &[u8], off: usize, what: &'static str) -> Result<u16> {
    array(b, off, what).map(u16::from_be_bytes)
}

pub fn u32(b: &[u8], off: usize, what: &'static str) -> Result<u32> {
    array(b, off, what).map(u32::from_be_bytes)
}

pub fn u64(b: &[u8], off: usize, what: &'static str) -> Result<u64> {
    array(b, off, what).map(u64::from_be_bytes)
}

/// A 64-bit file offset or size as an index.
pub fn index(v: u64, what: &'static str) -> Result<usize> {
    usize::try_from(v).map_err(|_| Error::Truncated(what))
}

/// The text up to the first zero byte, at most `max` bytes.
pub fn cstr(b: &[u8], off: usize, max: usize, what: &'static str) -> Result<String> {
    let rest = b.get(off..).ok_or(Error::Truncated(what))?;
    let rest = &rest[..rest.len().min(max)];
    let end = rest.iter().position(|&c| c == 0).ok_or(Error::Truncated(what))?;
    Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
}
