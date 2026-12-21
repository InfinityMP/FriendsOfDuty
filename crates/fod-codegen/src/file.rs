//! The file the exporter makes and the game runs from: the native code, and the program's memory as it is at the start.
//! It is made on the player's computer from the player's copy, and stays there.
//!
//! Eight bytes that say what it is, a SHA-256 of the rest, the length of a JSON head, the head, then the blocks it names.

use crate::program::Program;
use fod_container::image::{Export, Image, Import, Tls};
use fod_ppu::analyze::Analysis;
use fod_ppu::cpu;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"FODIMAGE";
/// Goes up with every change of this file or of the generated code's meaning; an older file is made again.
pub const VERSION: u32 = 4;

/// Blanks the console's own instructions, which nobody needs once they are translated: the file keeps no copy of them.
/// What was not translated stays: data between functions, and code nothing leads to, for the interpreter.
pub fn without_code(image: &mut Image, analysis: &Analysis) {
    for &(from, to) in analysis.functions.values().flat_map(|f| &f.blocks) {
        let at = |a: u32| (a - image.base) as usize;
        let range = at(from)..at(to);
        image.memory[range].fill(0);
    }
}

/// Everything the game needs to run a program.
#[derive(Debug)]
pub struct Stored {
    pub program: Program,
    pub images: Vec<Image>,
    /// SHA-256 of the package it was made from.
    pub source: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the game's image was made by another version; run the setup again")]
    Version,
    #[error("the game's image is damaged; run the setup again")]
    Damaged,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Serialize, Deserialize)]
struct Head {
    version: u32,
    layout: u32,
    source: String,
    /// The system it was made for: calls between code and host differ.
    system: String,
    code: usize,
    functions: usize,
    base: u32,
    size: u32,
    enter: u32,
    unknown: u32,
    images: Vec<ImageHead>,
}

#[derive(Serialize, Deserialize)]
struct ImageHead {
    name: String,
    base: u32,
    /// Bytes in memory, and how many of them are in the file: the rest are zeros.
    size: usize,
    stored: usize,
    entry: u32,
    toc: u32,
    tls: Option<(u32, u32, u32)>,
    imports: Vec<(String, u32, u32, bool, Option<u32>)>,
    exports: Vec<(String, u32, u32)>,
    /// Start and size of the sections that hold code.
    code: Vec<(u32, u32)>,
}

pub fn write(out: &mut impl std::io::Write, s: &Stored) -> Result<(), Error> {
    let p = &s.program;
    let stored = |m: &[u8]| m.iter().rposition(|&b| b != 0).map_or(0, |n| n + 1);
    let head = Head {
        version: VERSION,
        layout: cpu::LAYOUT,
        source: s.source.clone(),
        system: std::env::consts::OS.into(),
        code: p.code.len(),
        functions: p.functions.len(),
        base: p.base,
        size: p.size,
        enter: p.enter,
        unknown: p.unknown,
        images: s
            .images
            .iter()
            .map(|i| ImageHead {
                name: i.name.clone(),
                base: i.base,
                size: i.memory.len(),
                stored: stored(&i.memory),
                entry: i.entry,
                toc: i.toc,
                tls: i.tls.map(|t| (t.address, t.file_size, t.size)),
                imports: i.imports.iter().map(|i| (i.library.clone(), i.nid, i.slot, i.variable, i.target)).collect(),
                exports: i.exports.iter().map(|e| (e.library.clone(), e.nid, e.address)).collect(),
                code: i.code().map(|c| (c.addr, c.size)).collect(),
            })
            .collect(),
    };
    let head = serde_json::to_vec(&head).map_err(std::io::Error::from)?;
    let length = (head.len() as u64).to_le_bytes();
    let functions: Vec<u8> =
        p.functions.iter().flat_map(|f| [f.0.to_le_bytes(), f.1.to_le_bytes()]).flatten().collect();
    let mut blocks: Vec<&[u8]> = vec![&length, &head, &p.code, &functions];
    blocks.extend(s.images.iter().map(|i| &i.memory[..stored(&i.memory)]));
    let mut hash = Sha256::new();
    blocks.iter().for_each(|b| hash.update(b));
    out.write_all(MAGIC)?;
    out.write_all(&hash.finalize())?;
    for b in blocks {
        out.write_all(b)?;
    }
    Ok(())
}

pub fn read(b: &[u8]) -> Result<Stored, Error> {
    let mut rest = b.strip_prefix(MAGIC).ok_or(Error::Damaged)?;
    let mut take = |n: usize| {
        let (a, b) = rest.split_at_checked(n).ok_or(Error::Damaged)?;
        rest = b;
        Ok::<_, Error>(a)
    };
    let hash = take(32)?;
    if Sha256::digest(&b[40..])[..] != *hash {
        return Err(Error::Damaged);
    }
    let length = u64::from_le_bytes(take(8)?.try_into().map_err(|_| Error::Damaged)?);
    let head = take(usize::try_from(length).map_err(|_| Error::Damaged)?)?;
    #[derive(Deserialize)]
    struct Version {
        version: u32,
        layout: u32,
        system: String,
    }
    let v: Version = serde_json::from_slice(head).map_err(|_| Error::Damaged)?;
    if (v.version, v.layout, v.system.as_str()) != (VERSION, cpu::LAYOUT, std::env::consts::OS) {
        return Err(Error::Version);
    }
    let h: Head = serde_json::from_slice(head).map_err(|_| Error::Damaged)?;
    let code = take(h.code)?.to_vec();
    let word = |b: &[u8]| b.iter().rev().fold(0u32, |v, &b| v << 8 | u32::from(b));
    let functions: Vec<_> = take(h.functions.checked_mul(8).ok_or(Error::Damaged)?)?
        .chunks(8)
        .map(|f| (word(&f[..4]), word(&f[4..])))
        .collect();
    let inside = |at: u32| (at as usize) < code.len();
    let good = functions.iter().all(|&(guest, at)| guest.wrapping_sub(h.base) < h.size && inside(at));
    if !good || !inside(h.enter) || !inside(h.unknown) {
        return Err(Error::Damaged);
    }
    let mut images = Vec::new();
    for i in h.images {
        if i.stored > i.size || i.size > 1 << 28 {
            return Err(Error::Damaged);
        }
        let mut memory = take(i.stored)?.to_vec();
        memory.resize(i.size, 0);
        let import = |(library, nid, slot, variable, target)| Import { library, nid, slot, variable, target };
        images.push(Image {
            name: i.name,
            base: i.base,
            memory,
            entry: i.entry,
            toc: i.toc,
            sections: i
                .code
                .into_iter()
                .map(|(addr, size)| fod_container::self_file::Section { kind: 1, flags: 6, addr, size })
                .collect(),
            imports: i.imports.into_iter().map(import).collect(),
            exports: i.exports.into_iter().map(|(library, nid, address)| Export { library, nid, address }).collect(),
            pointers: Vec::new(),
            tls: i.tls.map(|(address, file_size, size)| Tls { address, file_size, size }),
        });
    }
    let program = Program { code, functions, base: h.base, size: h.size, enter: h.enter, unknown: h.unknown };
    Ok(Stored { program, images, source: h.source })
}
