//! PS3 packages, in both forms: Sony's own (AES) and the debug form repacks use (a SHA-1 key stream).

use crate::keys::{Key16, KeySet};
use crate::{Result, bad, be};
use ctr::cipher::{KeyIvInit, StreamCipher};
use sha1::{Digest, Sha1};
use std::io::{Read, Seek, SeekFrom};

const MAX_ENTRIES: u32 = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Retail,
    Debug,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// With `/` between folders; checked to stay inside the folder it is unpacked to on every system.
    pub path: String,
    pub size: u64,
    pub folder: bool,
    offset: u64,
}

enum Stream {
    Aes { key: Key16, iv: u128 },
    Sha1(Box<[u8; 64]>),
}

pub struct Pkg<R> {
    file: R,
    data: u64,
    data_size: u64,
    stream: Stream,
    pub form: Form,
    pub content_id: String,
    pub entries: Vec<Entry>,
}

impl<R: Read + Seek> Pkg<R> {
    pub fn open(mut file: R, keys: &KeySet) -> Result<Self> {
        let size = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let mut h = Vec::new();
        file.by_ref().take(0x80).read_to_end(&mut h)?;
        if h.get(..4) != Some(b"\x7fPKG") {
            return bad("this is not a PS3 package (PKG)");
        }
        let what = "PKG header";
        let (revision, platform) = (be::u16(&h, 4, what)?, be::u16(&h, 6, what)?);
        if platform != 1 {
            return bad("this package is not for the PS3");
        }
        let count = be::u32(&h, 0x14, what)?;
        let (total, data, data_size) = (be::u64(&h, 0x18, what)?, be::u64(&h, 0x20, what)?, be::u64(&h, 0x28, what)?);
        if total > size {
            return bad(format!("this package is incomplete: it should be {total} bytes and is {size}"));
        }
        if data.checked_add(data_size).is_none_or(|end| end > size) || count > MAX_ENTRIES {
            return bad("the package's header is damaged");
        }
        let digest: Key16 = be::array(&h, 0x60, what)?;
        let (form, stream) = if revision & 0x8000 != 0 {
            let iv = u128::from_be_bytes(be::array(&h, 0x70, what)?);
            (Form::Retail, Stream::Aes { key: keys.get("pkg.key")?, iv })
        } else {
            let mut seed = [0u8; 64];
            for (i, half) in [0, 0, 8, 8].into_iter().enumerate() {
                seed[i * 8..][..8].copy_from_slice(&digest[half..half + 8]);
            }
            (Form::Debug, Stream::Sha1(Box::new(seed)))
        };
        let content_id = be::cstr(&h, 0x30, 0x30, what).unwrap_or_default();
        let mut pkg = Self { file, data, data_size, stream, form, content_id, entries: Vec::new() };
        let table = pkg.read(0, u64::from(count) * 32)?;
        for e in table.as_chunks::<32>().0 {
            let what = "PKG file table";
            let (name_at, name_len) = (be::u32(e, 0, what)?, be::u32(e, 4, what)?);
            if name_len == 0 || name_len > 1024 {
                return bad("the package's file table is damaged, or the package key in the key file is wrong");
            }
            let name = pkg.read(u64::from(name_at), u64::from(name_len))?;
            let path = safe_path(&name)?;
            let folder = matches!(be::u32(e, 24, what)? & 0xFF, 4 | 18);
            let (offset, size) = (be::u64(e, 8, what)?, be::u64(e, 16, what)?);
            if !folder && offset.checked_add(size).is_none_or(|end| end > data_size) {
                return bad(format!("{path} lies outside the package"));
            }
            pkg.entries.push(Entry { path, size, folder, offset });
        }
        Ok(pkg)
    }

    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| !e.folder && e.path.eq_ignore_ascii_case(path))
    }

    /// A whole file, for small ones.
    pub fn read_file(&mut self, entry: &Entry) -> Result<Vec<u8>> {
        self.read(entry.offset, entry.size)
    }

    /// Hands a file over in pieces of at most `piece` bytes.
    pub fn stream_file<E: From<crate::Error>>(
        &mut self,
        entry: &Entry,
        piece: usize,
        mut sink: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut at = 0;
        while at < entry.size {
            let n = (entry.size - at).min(piece as u64);
            sink(&self.read(entry.offset + at, n)?)?;
            at += n;
        }
        Ok(())
    }

    fn read(&mut self, offset: u64, len: u64) -> Result<Vec<u8>> {
        if offset.checked_add(len).is_none_or(|end| end > self.data_size) {
            return Err(crate::Error::Truncated("package data"));
        }
        let block = offset / 16;
        let skip = (offset % 16) as usize;
        self.file.seek(SeekFrom::Start(self.data + block * 16))?;
        let mut b = vec![0; be::index(len, "package data")? + skip];
        self.file.read_exact(&mut b)?;
        match &self.stream {
            Stream::Aes { key, iv } => {
                let iv = iv.wrapping_add(u128::from(block)).to_be_bytes();
                ctr::Ctr128BE::<aes::Aes128>::new(key.into(), &iv.into()).apply_keystream(&mut b);
            }
            Stream::Sha1(seed) => {
                let mut seed = **seed;
                for (i, chunk) in b.chunks_mut(16).enumerate() {
                    seed[56..].copy_from_slice(&(block + i as u64).to_be_bytes());
                    let pad = Sha1::digest(seed);
                    chunk.iter_mut().zip(pad).for_each(|(c, p)| *c ^= p);
                }
            }
        }
        b.drain(..skip);
        Ok(b)
    }
}

/// A name from the package as a relative path that cannot leave its folder, on Windows either.
fn safe_path(name: &[u8]) -> Result<String> {
    let wrong = || crate::Error::Format("the package has a file name that is not allowed".to_string());
    let name = std::str::from_utf8(name).map_err(|_| wrong())?.trim_end_matches('\0');
    let reserved = |part: &str| {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    };
    let ok = !name.is_empty()
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.ends_with(['.', ' '])
                && !part.chars().any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c))
                && !reserved(part)
        });
    if ok { Ok(name.to_string()) } else { Err(wrong()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use std::io::Cursor;

    #[test]
    fn debug_package_round_trip() {
        let big: Vec<u8> = (0..100_000u32).map(|i| (i * 7) as u8).collect();
        let b = testkit::debug_pkg(&[("USRDIR/", b""), ("USRDIR/a.bin", &big), ("PARAM.SFO", b"hello")]);
        let mut p = Pkg::open(Cursor::new(&b), &KeySet::default()).unwrap();
        assert_eq!(p.form, Form::Debug);
        assert_eq!(p.content_id, "XX0000-TEST00000_00-0000000000000000");
        assert!(p.entries[0].folder);
        let e = p.find("usrdir/A.BIN").unwrap().clone();
        assert_eq!(p.read_file(&e).unwrap(), big);
        let mut pieces = Vec::new();
        p.stream_file::<crate::Error>(&e, 777, |b| {
            pieces.extend_from_slice(b);
            Ok(())
        })
        .unwrap();
        assert_eq!(pieces, big);
    }

    #[test]
    fn a_cut_package_says_so() {
        let b = testkit::debug_pkg(&[("a", b"0123456789")]);
        let e = Pkg::open(Cursor::new(&b[..b.len() - 1]), &KeySet::default()).err().unwrap().to_string();
        assert!(e.contains("incomplete"), "{e}");
    }

    #[test]
    fn names_that_escape_are_refused() {
        for n in ["../x", "a/../../x", "/etc/passwd", "C:/x", "a\\b", "a//b", "nul", "a/COM1.txt", "a/b.", "", "a\0b"] {
            assert!(safe_path(n.as_bytes()).is_err(), "{n:?}");
        }
        for n in ["USRDIR/main/pak.pk3", "UP0002-NPUB30065_00-X.edat", "common.txt"] {
            assert_eq!(safe_path(n.as_bytes()).unwrap(), n);
        }
    }

    proptest::proptest! {
        #[test]
        fn damage_never_panics(at in 0usize..400, v in 0u8..=255, cut in 0usize..400) {
            let mut b = testkit::debug_pkg(&[("USRDIR/a", b"0123456789abcdef0"), ("b", b"x")]);
            let n = b.len();
            b[at % n] = v;
            b.truncate(n - cut % n);
            if let Ok(mut p) = Pkg::open(Cursor::new(&b), &KeySet::default()) {
                for e in p.entries.clone() {
                    let _ = p.read_file(&e);
                }
            }
        }
    }
}
