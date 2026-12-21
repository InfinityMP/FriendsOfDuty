//! Makes small packages and executables for tests, sealed with made-up keys, so that every step can be tested with
//! nothing of the game. Compiled only for tests (the `testkit` feature).

use crate::keys::{Key16, KeySet};
use crate::rap;
use crate::self_file::{Elf, Header, Section};
use aes::cipher::{BlockEncryptMut, KeyIvInit, StreamCipher, block_padding::NoPadding};
use hmac::{Hmac, Mac};
use sha1::{Digest, Sha1};

/// A complete key file with keys that are not a console's.
pub const KEY_FILE: &str = "[pkg]\nkey = 07070707070707070707070707070707\n\
    [rap]\nkey = 01010101010101010101010101010101\npbox = 0C0306040 10B0F080207 00050A0E0D09\n\
    e1 = 02020202020202020202020202020202\ne2 = 03030303030303030303030303030303\n\
    [npdrm]\nklic_key = 04040404040404040404040404040404\nklic_free = 05050505050505050505050505050505\n\
    [self.npdrm.1]\nriv = 08080808080808080808080808080808\n\
    erk = 0606060606060606060606060606060606060606060606060606060606060606\n";

pub fn keys() -> KeySet {
    KeySet::parse(KEY_FILE).expect("the made-up key file is right")
}

/// A debug package holding `files` (path, bytes; a path ending in `/` is a folder).
pub fn debug_pkg(files: &[(&str, &[u8])]) -> Vec<u8> {
    let pad = |v: &mut Vec<u8>| v.resize(v.len().next_multiple_of(16), 0);
    let (mut names, mut data, mut places) = (Vec::new(), Vec::new(), Vec::new());
    for (name, bytes) in files {
        let trimmed = name.trim_end_matches('/');
        places.push((names.len(), trimmed.len(), data.len(), bytes.len(), trimmed.len() != name.len()));
        names.extend(trimmed.bytes());
        data.extend(*bytes);
        pad(&mut names);
        pad(&mut data);
    }
    let names_at = files.len() * 32;
    let data_at = names_at + names.len();
    let mut body = Vec::new();
    for (name, name_len, at, len, folder) in places {
        body.extend(((names_at + name) as u32).to_be_bytes());
        body.extend((name_len as u32).to_be_bytes());
        body.extend(((data_at + at) as u64).to_be_bytes());
        body.extend((len as u64).to_be_bytes());
        body.extend(if folder { 0x8000_0004u32 } else { 0x8000_0003 }.to_be_bytes());
        body.extend([0; 4]);
    }
    body.extend(names);
    body.extend(data);
    let mut h = b"\x7fPKG\0\0\0\x01".to_vec();
    h.resize(0x14, 0);
    h.extend((files.len() as u32).to_be_bytes());
    h.extend((0x80 + body.len() as u64).to_be_bytes());
    h.extend(0x80u64.to_be_bytes());
    h.extend((body.len() as u64).to_be_bytes());
    h.extend(b"XX0000-TEST00000_00-0000000000000000");
    h.resize(0x80, 0);
    let mut seed = [0u8; 64];
    for (i, chunk) in body.chunks_mut(16).enumerate() {
        seed[56..].copy_from_slice(&(i as u64).to_be_bytes());
        chunk.iter_mut().zip(Sha1::digest(seed)).for_each(|(c, p)| *c ^= p);
    }
    h.extend(body);
    h
}

/// A `PARAM.SFO` with these texts.
pub fn sfo(texts: &[(&str, &str)]) -> Vec<u8> {
    let (mut index, mut names, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (name, text) in texts {
        index.extend((names.len() as u16).to_le_bytes());
        index.extend(0x0204u16.to_le_bytes());
        for v in [text.len() + 1, text.len() + 1, data.len()] {
            index.extend((v as u32).to_le_bytes());
        }
        names.extend(name.bytes().chain([0]));
        data.extend(text.bytes().chain([0]));
    }
    let names_at = 0x14 + index.len();
    let mut b = b"\0PSF\x01\x01\0\0".to_vec();
    for v in [names_at, names_at + names.len(), texts.len()] {
        b.extend((v as u32).to_le_bytes());
    }
    b.extend(index);
    b.extend(names);
    b.extend(data);
    b
}

fn put(b: &mut [u8], at: usize, words: &[u32]) {
    for (i, w) in words.iter().enumerate() {
        b[at + i * 4..][..4].copy_from_slice(&w.to_be_bytes());
    }
}

fn load(vaddr: u32, paddr: u32, kind: u32, data: &[u8]) -> (Header, Vec<u8>) {
    let size = data.len() as u32;
    (Header { kind, flags: 5, vaddr, paddr, offset: 0, file_size: size, mem_size: size }, data.to_vec())
}

/// A program at 0x10000 with this code: a descriptor to its start, no imports.
pub fn program(code: &[u32]) -> Elf {
    let mut text = vec![0; 0x1000];
    put(&mut text, 0, code);
    // The parameter block at 0x10F00: size, marker, two versions, then empty lists of exports and imports.
    put(&mut text, 0xF00, &[0x40, 0x1B43_4CEC, 0, 0, 0, 0, 0, 0]);
    let mut data = vec![0; 0x100];
    put(&mut data, 0, &[0x1_0000, 0x2_8000]);
    let parts = [
        load(0x1_0000, 0x1_0000, 1, &text),
        load(0x2_0000, 0x2_0000, 1, &data),
        load(0x1_0F00, 0, 0x6000_0002, &text[0xF00..0xF40]),
    ];
    let (headers, data) = parts.into_iter().unzip();
    Elf {
        kind: 2,
        entry: 0x2_0000,
        headers,
        data,
        sections: vec![
            Section { kind: 1, flags: 6, addr: 0x1_0000, size: code.len() as u32 * 4 },
            Section { kind: 1, flags: 3, addr: 0x2_0000, size: 0x100 },
        ],
    }
}

/// A module with this code and one descriptor to its start.
pub fn module(name: &str, code: &[u32]) -> Elf {
    let mut text = vec![0; 0x1000];
    put(&mut text, 0, code);
    let info = 0x800;
    text[info + 4..][..name.len()].copy_from_slice(name.as_bytes());
    let mut relocations = Vec::new();
    for (at, value) in [(0xC00u64, 0u64), (0xC04, 0x8C00), (info as u64 + 32, 0x8C00)] {
        relocations.extend(at.to_be_bytes());
        relocations.extend([0, 0, 0, 0]);
        relocations.extend(1u32.to_be_bytes());
        relocations.extend(value.to_be_bytes());
    }
    let parts = [load(0, info as u32, 1, &text), load(0, 0, 0x7000_00A4, &relocations)];
    let (headers, data) = parts.into_iter().unzip();
    let sections = vec![Section { kind: 1, flags: 6, addr: 0, size: code.len() as u32 * 4 }];
    Elf { kind: 0xFFA4, entry: 0, headers, data, sections }
}

/// Seals an executable for the licence `licence`, as [`crate::self_file::decrypt`] opens it.
pub fn seal(elf: &Elf, keys: &KeySet, licence: &[u8]) -> Vec<u8> {
    let count = elf.headers.len();
    let (elf_at, headers_at) = (0x90, 0xD0);
    let control = (headers_at + count * 56).next_multiple_of(16);
    let metadata = control + 0x90;
    let vault_at = 0x20 + count * 0x30;
    let header_size = metadata + 0x60 + vault_at + count * 0x80;

    let mut b = b"SCE\0\0\0\0\x02\0\x01\0\x01".to_vec();
    b.extend((metadata as u32).to_be_bytes());
    let sections_at = header_size + elf.data.iter().map(|d| d.len().next_multiple_of(16)).sum::<usize>();
    for v in [header_size, 0, 3, 0x70, elf_at, headers_at, sections_at, 0, 0, control, 0x90, 0] {
        b.extend((v as u64).to_be_bytes());
    }
    b.resize(header_size, 0);
    put(&mut b, 0x70 + 12, &[8]);
    b[elf_at..][..6].copy_from_slice(b"\x7fELF\x02\x02");
    b[elf_at + 0x10..][..4].copy_from_slice(&[(elf.kind >> 8) as u8, elf.kind as u8, 0, 21]);
    put(&mut b, elf_at + 0x1C, &[elf.entry]);
    b[elf_at + 0x39] = count as u8;
    b[elf_at + 0x3D] = elf.sections.len() as u8;
    for (i, h) in elf.headers.iter().enumerate() {
        let at = headers_at + i * 56;
        put(&mut b, at, &[h.kind, h.flags]);
        put(&mut b, at + 8, &[0, h.offset as u32, 0, h.vaddr, 0, h.paddr, 0, h.file_size, 0, h.mem_size]);
    }
    put(&mut b, control, &[3, 0x90]);
    b[control + 16..][..4].copy_from_slice(b"NPD\0");
    put(&mut b, control + 20, &[1, 2]);
    b[control + 32..][..4].copy_from_slice(b"TEST");

    let mut meta = vec![0; header_size - metadata - 0x60];
    put(&mut meta, 0xC, &[count as u32, count as u32 * 8]);
    for (i, d) in elf.data.iter().enumerate() {
        let (key, iv, mac_key) = ([i as u8 + 1; 16], [i as u8 + 0x40; 16], [i as u8 + 0x80; 0x40]);
        let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(&mac_key).expect("any length is a key");
        let mut sealed = d.clone();
        ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into()).apply_keystream(&mut sealed);
        mac.update(d);
        let slot = i as u32 * 8;
        let at = 0x20 + i * 0x30;
        put(&mut meta, at, &[0, b.len() as u32, 0, d.len() as u32, 2, i as u32, 2, slot + 2, 3, slot, slot + 1, 1]);
        let v = vault_at + i * 0x80;
        meta[v..][..16].copy_from_slice(&key);
        meta[v + 16..][..16].copy_from_slice(&iv);
        meta[v + 32..][..20].copy_from_slice(&mac.finalize().into_bytes());
        meta[v + 64..][..64].copy_from_slice(&mac_key);
        b.extend(sealed);
        b.resize(b.len().next_multiple_of(16), 0);
    }
    for s in &elf.sections {
        put_section(&mut b, s);
    }

    let (key, iv) = ([0x21u8; 16], [0x22u8; 16]);
    ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into()).apply_keystream(&mut meta);
    b[metadata + 0x60..header_size].copy_from_slice(&meta);
    let mut info = [0u8; 0x40];
    info[..16].copy_from_slice(&key);
    info[0x20..0x30].copy_from_slice(&iv);
    let erk: [u8; 32] = keys.get("self.npdrm.1.erk").expect("a made-up key");
    let riv: Key16 = keys.get("self.npdrm.1.riv").expect("a made-up key");
    let layer = rap::klicensee(keys, licence).and_then(|k| rap::layer_key(keys, &k)).expect("a made-up licence");
    let sealed =
        cbc::Encryptor::<aes::Aes256>::new(&erk.into(), &riv.into()).encrypt_padded_vec_mut::<NoPadding>(&info);
    let sealed =
        cbc::Encryptor::<aes::Aes128>::new(&layer.into(), &[0; 16].into()).encrypt_padded_vec_mut::<NoPadding>(&sealed);
    b[metadata + 0x20..][..0x40].copy_from_slice(&sealed);
    b
}

fn put_section(b: &mut Vec<u8>, s: &Section) {
    let at = b.len();
    b.resize(at + 64, 0);
    put(b, at, &[0, s.kind, 0, s.flags as u32, 0, s.addr, 0, 0, 0, s.size]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Image;
    use crate::{Error, self_file};

    #[test]
    fn sealed_executables_open_with_their_licence_only() {
        let keys = keys();
        assert!(keys.problems().is_empty());
        let good = rap::klicensee(&keys, &[1; 16]).unwrap();
        let other = rap::klicensee(&keys, &[2; 16]).unwrap();
        for elf in [program(&[0x4E80_0020]), module("mod", &[0x4E80_0020])] {
            let b = seal(&elf, &keys, &[1; 16]);
            assert_eq!(self_file::licence(&b).unwrap().unwrap().kind, 2);
            assert!(matches!(self_file::decrypt(&b, &keys, &[other]), Err(Error::Licence(id)) if id == "TEST"));
            let open = self_file::decrypt(&b, &keys, &[other, good]).unwrap();
            assert_eq!((&open.data, &open.headers, &open.sections), (&elf.data, &elf.headers, &elf.sections));
            let image = Image::load("x", &open, 0x0200_0000).unwrap();
            assert!(image.is_code(if elf.kind == 2 { 0x1_0000 } else { 0x0200_0000 }));

            let mut damaged = b.clone();
            let at = damaged.windows(16).rposition(|w| w != [0; 16]).unwrap() - 0x100;
            damaged[at] ^= 1;
            let _ = self_file::decrypt(&damaged, &keys, &[good]);
        }
    }

    #[test]
    fn a_changed_byte_of_code_is_noticed() {
        let keys = keys();
        let good = rap::klicensee(&keys, &[1; 16]).unwrap();
        let elf = program(&[0x4E80_0020]);
        let mut b = seal(&elf, &keys, &[1; 16]);
        let body: usize = elf.data.iter().map(|d| d.len()).sum::<usize>() + elf.sections.len() * 64;
        let at = b.len() - body + 5;
        b[at] ^= 1;
        let e = self_file::decrypt(&b, &keys, &[good]).unwrap_err().to_string();
        assert!(e.contains("damaged"), "{e}");
    }
}
