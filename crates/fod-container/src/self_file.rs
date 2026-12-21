//! SELF and SPRX: the console's signed and encrypted ELF. Decrypted in memory only.

use crate::keys::{Key16, KeySet};
use crate::{Error, Result, bad, be, rap};
use aes::cipher::{BlockDecryptMut, KeyIvInit, StreamCipher, block_padding::NoPadding};
use hmac::{Hmac, Mac};
use sha1::Sha1;

const APP: u32 = 4;
const NPDRM: u32 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Licence {
    /// 1 network, 2 local (a licence file), 3 free.
    pub kind: u32,
    pub content_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: u32,
    pub flags: u32,
    pub vaddr: u32,
    pub paddr: u32,
    pub offset: u64,
    pub file_size: u32,
    pub mem_size: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: u32,
    pub flags: u64,
    pub addr: u32,
    pub size: u32,
}

impl Section {
    pub fn is_code(&self) -> bool {
        self.flags & 4 != 0
    }
    pub fn contains(&self, addr: u32) -> bool {
        addr.wrapping_sub(self.addr) < self.size
    }
}

/// A decrypted program or module.
#[derive(Clone, Debug)]
pub struct Elf {
    pub kind: u16,
    pub entry: u32,
    pub headers: Vec<Header>,
    /// What each program header holds in the file.
    pub data: Vec<Vec<u8>>,
    pub sections: Vec<Section>,
}

/// What a SELF says of itself before anything is decrypted.
pub fn licence(b: &[u8]) -> Result<Option<Licence>> {
    Outer::parse(b).map(|o| o.licence)
}

struct Outer {
    revision: u16,
    metadata: usize,
    header_size: usize,
    elf: usize,
    program_headers: usize,
    section_headers: usize,
    kind: u32,
    licence: Option<Licence>,
}

impl Outer {
    fn parse(b: &[u8]) -> Result<Self> {
        let what = "SELF header";
        if be::slice(b, 0, 4, what)? != b"SCE\0" {
            return bad("this is not a PS3 executable (SELF)");
        }
        let at = |off| be::u64(b, off, what).and_then(|v| be::index(v, what));
        let app = at(0x28)?;
        let (mut c, control_len) = (at(0x58)?, at(0x60)?);
        let end = c.checked_add(control_len).ok_or(Error::Truncated(what))?;
        let mut licence = None;
        while c < end {
            let (kind, size) = (be::u32(b, c, what)?, be::u32(b, c + 4, what)? as usize);
            if kind == 3 {
                if be::slice(b, c + 16, 4, what)? != b"NPD\0" {
                    return bad("the executable's licence block is damaged");
                }
                licence =
                    Some(Licence { kind: be::u32(b, c + 24, what)?, content_id: be::cstr(b, c + 32, 0x31, what)? });
            }
            if size < 16 {
                return bad("the executable's control blocks are damaged");
            }
            c += size;
        }
        Ok(Self {
            revision: be::u16(b, 8, what)?,
            metadata: be::u32(b, 0xC, what)? as usize,
            header_size: at(0x10)?,
            elf: at(0x30)?,
            program_headers: at(0x38)?,
            section_headers: at(0x40)?,
            kind: be::u32(b, app.checked_add(12).ok_or(Error::Truncated(what))?, what)?,
            licence,
        })
    }
}

/// Decrypts a SELF or SPRX, trying each content key where it needs one.
pub fn decrypt(b: &[u8], keys: &KeySet, klicensees: &[Key16]) -> Result<Elf> {
    let outer = Outer::parse(b)?;
    let what = "SELF metadata";
    if outer.revision & 0x8000 != 0 {
        return bad("debug executables are not supported");
    }
    let family = match outer.kind {
        APP => "app",
        NPDRM => "npdrm",
        other => return bad(format!("this executable is of an unknown kind ({other})")),
    };
    let erk: [u8; 32] = keys.get(&format!("self.{family}.{}.erk", outer.revision))?;
    let riv: Key16 = keys.get(&format!("self.{family}.{}.riv", outer.revision))?;
    let info_at = outer.metadata.checked_add(0x20).ok_or(Error::Truncated(what))?;
    let sealed: [u8; 0x40] = be::array(b, info_at, what)?;

    let open = |layer: Option<Key16>| -> Option<[u8; 0x40]> {
        let mut info = sealed;
        if let Some(k) = layer {
            cbc::Decryptor::<aes::Aes128>::new(&k.into(), &[0; 16].into())
                .decrypt_padded_mut::<NoPadding>(&mut info)
                .ok()?;
        }
        cbc::Decryptor::<aes::Aes256>::new(&erk.into(), &riv.into()).decrypt_padded_mut::<NoPadding>(&mut info).ok()?;
        (info[0x10..0x20] == [0; 16] && info[0x30..0x40] == [0; 16]).then_some(info)
    };
    let info = match &outer.licence {
        None => open(None).ok_or_else(|| Error::Format("the key file's keys do not open this executable".into()))?,
        Some(l) => {
            let candidates = if l.kind == 3 { vec![keys.get("npdrm.klic_free")?] } else { klicensees.to_vec() };
            let mut found = None;
            for k in &candidates {
                found = open(Some(rap::layer_key(keys, k)?));
                if found.is_some() {
                    break;
                }
            }
            found.ok_or_else(|| Error::Licence(l.content_id.clone()))?
        }
    };

    let meta = be::slice(
        b,
        info_at + 0x40,
        outer.header_size.checked_sub(info_at + 0x40).ok_or(Error::Truncated(what))?,
        what,
    )?;
    let mut meta = meta.to_vec();
    aes_ctr(&be::array(&info, 0, what)?, &be::array(&info, 0x20, what)?, &mut meta);
    let (count, key_count) = (be::u32(&meta, 0xC, what)? as usize, be::u32(&meta, 0x10, what)? as usize);
    if count > 256 || key_count > 4096 {
        return bad("the executable's metadata is damaged");
    }
    let vault = be::slice(&meta, 0x20 + count * 0x30, key_count * 16, what)?;

    let elf_header = be::slice(b, outer.elf, 0x40, "ELF header")?;
    let headers = program_headers(b, elf_header, outer.program_headers)?;
    let mut data = vec![Vec::new(); headers.len()];
    for s in meta[0x20..0x20 + count * 0x30].as_chunks::<0x30>().0 {
        let [kind, index, hashed, hash_at, encrypted, key_at, iv_at, compressed] = {
            let mut w = [0u32; 8];
            for (i, w) in w.iter_mut().enumerate() {
                *w = be::u32(s, 0x10 + i * 4, what)?;
            }
            w
        };
        if kind != 2 {
            continue; // section headers and the like, which are not encrypted
        }
        let (at, size) = (be::index(be::u64(s, 0, what)?, what)?, be::index(be::u64(s, 8, what)?, what)?);
        let mut bytes = be::slice(b, at, size, "executable's code or data")?.to_vec();
        if encrypted == 3 {
            let key = be::array(vault, key_at as usize * 16, what)?;
            let iv = be::array(vault, iv_at as usize * 16, what)?;
            aes_ctr(&key, &iv, &mut bytes);
        }
        if hashed == 2 {
            let at = hash_at as usize * 16;
            let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(be::slice(vault, at + 0x20, 0x40, what)?)
                .map_err(|_| Error::Truncated(what))?;
            mac.update(&bytes);
            mac.verify_slice(be::slice(vault, at, 20, what)?)
                .map_err(|_| Error::Format("the executable is damaged: its contents do not match their hash".into()))?;
        }
        if compressed == 2 {
            return bad("compressed executables are not supported");
        }
        if let Some(slot) = data.get_mut(index as usize) {
            *slot = bytes;
        }
    }
    for (h, d) in headers.iter().zip(&mut data) {
        if d.len() < h.file_size as usize && matches!(h.kind, 1 | 0x7000_00A4) {
            return bad("part of the executable is missing");
        }
        d.truncate(h.file_size as usize);
    }
    Ok(Elf {
        kind: be::u16(elf_header, 0x10, "ELF header")?,
        entry: small(be::u64(elf_header, 0x18, "ELF header")?)?,
        headers,
        data,
        sections: section_headers(b, elf_header, outer.section_headers),
    })
}

fn small(v: u64) -> Result<u32> {
    u32::try_from(v).map_err(|_| Error::Format("an address in the executable is out of range".into()))
}

fn program_headers(b: &[u8], elf: &[u8], at: usize) -> Result<Vec<Header>> {
    let what = "program headers";
    let ident_ok = elf[..4] == *b"\x7fELF" && elf[4] == 2 && elf[5] == 2;
    if !ident_ok || be::u16(elf, 0x12, what)? != 21 {
        return bad("the executable is not PowerPC code");
    }
    (0..be::u16(elf, 0x38, what)? as usize)
        .map(|i| {
            let h = be::slice(b, at.checked_add(i * 56).ok_or(Error::Truncated(what))?, 56, what)?;
            Ok(Header {
                kind: be::u32(h, 0, what)?,
                flags: be::u32(h, 4, what)?,
                offset: be::u64(h, 8, what)?,
                vaddr: small(be::u64(h, 16, what)?)?,
                paddr: small(be::u64(h, 24, what)?)?,
                file_size: small(be::u64(h, 32, what)?)?,
                mem_size: small(be::u64(h, 40, what)?)?,
            })
        })
        .collect()
}

/// The section table is a help, not a need: a stripped file has none.
fn section_headers(b: &[u8], elf: &[u8], at: usize) -> Vec<Section> {
    let what = "section headers";
    let read = |i: usize| -> Result<Section> {
        let s = be::slice(b, at.checked_add(i * 64).ok_or(Error::Truncated(what))?, 64, what)?;
        Ok(Section {
            kind: be::u32(s, 4, what)?,
            flags: be::u64(s, 8, what)?,
            addr: small(be::u64(s, 16, what)?)?,
            size: small(be::u64(s, 32, what)?)?,
        })
    };
    let count = be::u16(elf, 0x3C, what).unwrap_or(0) as usize;
    if at == 0 { Vec::new() } else { (0..count).map(read).collect::<Result<_>>().unwrap_or_default() }
}

fn aes_ctr(key: &Key16, iv: &Key16, data: &mut [u8]) {
    ctr::Ctr128BE::<aes::Aes128>::new(key.into(), iv.into()).apply_keystream(data);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubbish_is_refused() {
        let keys = crate::testkit::keys();
        assert!(decrypt(b"", &keys, &[]).is_err());
        assert!(decrypt(b"\x7fELF", &keys, &[]).is_err());
        let mut b = b"SCE\0".to_vec();
        b.resize(0x1000, 0xFF);
        assert!(decrypt(&b, &keys, &[]).is_err());
    }

    proptest::proptest! {
        #[test]
        fn damage_never_panics(b in proptest::collection::vec(0u8..=255, 0..1500), low in 0u8..=255) {
            let keys = crate::testkit::keys();
            let mut b = b;
            if b.len() > 0x80 {
                b[..4].copy_from_slice(b"SCE\0");
                for at in (0x10..0x68).step_by(8) {
                    b[at..at + 6].fill(0); // offsets that reach into the file
                }
                b[9] = 1;
                b[8] = low & 1;
            }
            let _ = decrypt(&b, &keys, &[[0; 16]]);
        }
    }
}
