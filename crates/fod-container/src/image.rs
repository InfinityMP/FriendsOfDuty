//! A program or module as it lies in the console's memory: placed at its address, relocated, its imports and exports read.

use crate::self_file::{Elf, Section};
use crate::{Error, Result, bad, be};
use std::collections::HashMap;

const LOAD: u32 = 1;
const TLS: u32 = 7;
const PROC_PRX_PARAM: u32 = 0x6000_0002;
const PRX_RELOCATIONS: u32 = 0x7000_00A4;
/// More than any module needs; a damaged size must not ask for gigabytes.
const MAX_IMAGE: u32 = 0x1000_0000;

/// A function or variable another module (or the console) provides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub library: String,
    pub nid: u32,
    /// A function: where its descriptor's address goes when the import is resolved. A variable: where the list of
    /// places that use its address is.
    pub slot: u32,
    pub variable: bool,
    /// Its address in another image of the same program, once [`link`] found it there.
    pub target: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub library: String,
    pub nid: u32,
    /// The address of the function's descriptor, or of the variable.
    pub address: u32,
}

/// What each thread gets a copy of at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tls {
    pub address: u32,
    /// Bytes to copy from `address`; the rest of `size` is zeros.
    pub file_size: u32,
    pub size: u32,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub name: String,
    /// The first address, a multiple of 64 KiB.
    pub base: u32,
    /// Everything from `base` on, zero-filled where the file has nothing.
    pub memory: Vec<u8>,
    /// Descriptor of the entry function; 0 for a module.
    pub entry: u32,
    /// The TOC register's value.
    pub toc: u32,
    pub sections: Vec<Section>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    /// Addresses of the words a relocation wrote an address to. Empty for a program, which has a fixed place.
    pub pointers: Vec<u32>,
    pub tls: Option<Tls>,
}

impl Image {
    /// Places `elf`: a program where it says, a module at `base`.
    pub fn load(name: &str, elf: &Elf, base: u32) -> Result<Self> {
        let module = elf.kind == 0xFFA4;
        if !module && elf.kind != 2 {
            return bad(format!("{name} is neither a program nor a module"));
        }
        let shift = if module { base } else { 0 };
        let loads: Vec<_> =
            elf.headers.iter().zip(&elf.data).filter(|(h, _)| h.kind == LOAD && h.mem_size > 0).collect();
        let overflow = || Error::Format(format!("{name} does not fit in memory"));
        let mut end = 0u32;
        let mut start = u32::MAX;
        for (h, _) in &loads {
            let at = h.vaddr.checked_add(shift).ok_or_else(overflow)?;
            start = start.min(at);
            end = end.max(at.checked_add(h.mem_size).ok_or_else(overflow)?);
        }
        let start = start & !0xFFFF;
        if end <= start || end - start > MAX_IMAGE {
            return Err(overflow());
        }
        let mut memory = vec![0; (end - start) as usize];
        for (h, d) in &loads {
            let at = (h.vaddr + shift - start) as usize;
            let n = d.len().min(h.mem_size as usize);
            memory[at..at + n].copy_from_slice(&d[..n]);
        }
        let sections = elf
            .sections
            .iter()
            .filter(|s| s.flags & 2 != 0 && s.size > 0)
            .map(|s| Section { addr: s.addr.wrapping_add(shift), ..*s })
            .collect();
        let mut image = Self {
            name: name.to_string(),
            base: start,
            memory,
            entry: if module { 0 } else { elf.entry },
            toc: 0,
            sections,
            imports: Vec::new(),
            exports: Vec::new(),
            pointers: Vec::new(),
            tls: elf.headers.iter().find(|h| h.kind == TLS).map(|h| Tls {
                address: h.vaddr.wrapping_add(shift),
                file_size: h.file_size.min(h.mem_size),
                size: h.mem_size,
            }),
        };
        let what = "module information";
        if module {
            image.relocate(elf, base)?;
            let first = elf.headers.first().ok_or(Error::Truncated(what))?;
            let info = (u64::from(first.paddr).checked_sub(first.offset))
                .and_then(|v| u32::try_from(v).ok())
                .and_then(|v| v.checked_add(first.vaddr)?.checked_add(base))
                .ok_or(Error::Truncated(what))?;
            image.name = image.cstr(info + 4, 28)?;
            image.toc = image.u32(info + 32)?;
            image.exports = image.read_exports(image.u32(info + 36)?, image.u32(info + 40)?)?;
            image.imports = image.read_imports(image.u32(info + 44)?, image.u32(info + 48)?)?;
        } else {
            image.toc = image.u32(image.entry.wrapping_add(4))?;
            if let Some(p) = elf.headers.iter().find(|h| h.kind == PROC_PRX_PARAM) {
                if image.u32(p.vaddr.wrapping_add(4))? != 0x1B43_4CEC {
                    return bad(format!("{name} was not decrypted correctly"));
                }
                image.exports = image.read_exports(image.u32(p.vaddr + 16)?, image.u32(p.vaddr + 20)?)?;
                image.imports = image.read_imports(image.u32(p.vaddr + 24)?, image.u32(p.vaddr + 28)?)?;
            }
        }
        Ok(image)
    }

    pub fn end(&self) -> u32 {
        self.base + self.memory.len() as u32
    }

    pub fn bytes(&self, addr: u32, len: usize) -> Result<&[u8]> {
        let at = addr.checked_sub(self.base).ok_or(Error::Truncated("memory outside the program"))?;
        be::slice(&self.memory, at as usize, len, "memory outside the program")
    }

    pub fn u32(&self, addr: u32) -> Result<u32> {
        Ok(u32::from_be_bytes(be::array(self.bytes(addr, 4)?, 0, "memory")?))
    }

    pub fn u16(&self, addr: u32) -> Result<u16> {
        Ok(u16::from_be_bytes(be::array(self.bytes(addr, 2)?, 0, "memory")?))
    }

    pub fn cstr(&self, addr: u32, max: usize) -> Result<String> {
        let at = addr.checked_sub(self.base).ok_or(Error::Truncated("memory outside the program"))?;
        be::cstr(&self.memory, at as usize, max, "a name in the program")
    }

    /// The sections that hold code, in order.
    pub fn code(&self) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(|s| s.is_code())
    }

    pub fn is_code(&self, addr: u32) -> bool {
        self.code().any(|s| s.contains(addr))
    }

    fn put(&mut self, addr: u32, bytes: &[u8]) -> Result<()> {
        let at = addr.checked_sub(self.base).ok_or(Error::Truncated("relocation"))? as usize;
        let slot = at.checked_add(bytes.len()).and_then(|e| self.memory.get_mut(at..e));
        slot.ok_or(Error::Truncated("relocation"))?.copy_from_slice(bytes);
        Ok(())
    }

    fn relocate(&mut self, elf: &Elf, base: u32) -> Result<()> {
        let what = "relocations";
        let segment = |i: u8| {
            elf.headers.get(i as usize).map(|h| h.vaddr.wrapping_add(base)).ok_or(Error::Truncated("relocations"))
        };
        for (_, d) in elf.headers.iter().zip(&elf.data).filter(|(h, _)| h.kind == PRX_RELOCATIONS) {
            for r in d.as_chunks::<24>().0 {
                let at = segment(r[11])?.wrapping_add(be::u64(r, 0, what)? as u32);
                let from = if r[10] == 0xFF { 0 } else { segment(r[10])? };
                let value = from.wrapping_add(be::u64(r, 16, what)? as u32);
                match be::u32(r, 12, what)? {
                    1 => {
                        self.put(at, &value.to_be_bytes())?;
                        self.pointers.push(at);
                    }
                    4 => self.put(at, &(value as u16).to_be_bytes())?,
                    5 => self.put(at, &((value >> 16) as u16).to_be_bytes())?,
                    6 => self.put(at, &((value.wrapping_add(0x8000) >> 16) as u16).to_be_bytes())?,
                    57 => {
                        let old = self.u16(at)?;
                        self.put(at, &(value as u16 & !3 | old & 3).to_be_bytes())?;
                    }
                    other => return bad(format!("{} has a relocation of an unknown kind ({other})", self.name)),
                }
            }
        }
        self.pointers.sort_unstable();
        self.pointers.dedup();
        Ok(())
    }

    /// The library tables between two addresses: (entry address, functions, variables).
    fn tables(&self, mut at: u32, end: u32) -> Result<Vec<(u32, u16, u16)>> {
        let mut out = Vec::new();
        while at < end {
            let size = self.bytes(at, 1)?[0];
            if size < 0x1C || out.len() > 4096 {
                return bad(format!("{} has a damaged library table", self.name));
            }
            out.push((at, self.u16(at + 6)?, self.u16(at + 8)?));
            at += u32::from(size);
        }
        Ok(out)
    }

    fn read_imports(&self, at: u32, end: u32) -> Result<Vec<Import>> {
        let mut out = Vec::new();
        for (t, functions, variables) in self.tables(at, end)? {
            let library = self.cstr(self.u32(t + 16)?, 64)?;
            for (count, variable, nids, slots) in [(functions, false, 20, 24), (variables, true, 28, 32)] {
                if count == 0 {
                    continue;
                }
                let (nids, slots) = (self.u32(t + nids)?, self.u32(t + slots)?);
                for i in 0..u32::from(count) {
                    let nid = self.u32(nids.wrapping_add(i * 4))?;
                    out.push(Import {
                        library: library.clone(),
                        nid,
                        slot: slots.wrapping_add(i * 4),
                        variable,
                        target: None,
                    });
                }
            }
        }
        Ok(out)
    }

    fn read_exports(&self, at: u32, end: u32) -> Result<Vec<Export>> {
        let mut out = Vec::new();
        for (t, functions, variables) in self.tables(at, end)? {
            let name = self.u32(t + 16)?;
            let library = if name == 0 { String::new() } else { self.cstr(name, 64)? };
            let (nids, addresses) = (self.u32(t + 20)?, self.u32(t + 24)?);
            for i in 0..u32::from(functions) + u32::from(variables) {
                let nid = self.u32(nids.wrapping_add(i * 4))?;
                let address = self.u32(addresses.wrapping_add(i * 4))?;
                out.push(Export { library: library.clone(), nid, address });
            }
        }
        Ok(out)
    }
}

/// Connects images that import from each other, as the console does when it loads them. Before the code is analysed:
/// the address of a variable can be part of instructions.
pub fn link(images: &mut [Image]) -> Result<()> {
    let exports: HashMap<(String, u32), u32> = images
        .iter()
        .flat_map(|i| &i.exports)
        .filter(|e| !e.library.is_empty())
        .map(|e| ((e.library.clone(), e.nid), e.address))
        .collect();
    for image in images {
        let mut imports = std::mem::take(&mut image.imports);
        for i in &mut imports {
            i.target = exports.get(&(i.library.clone(), i.nid)).copied();
            let Some(target) = i.target else { continue };
            if !i.variable {
                image.put(i.slot, &target.to_be_bytes())?;
                continue;
            }
            // A list of the places that use it: kind (as in relocations), place, what to add. Kind 0 ends it.
            let mut at = image.u32(i.slot)?;
            loop {
                let (kind, place, add) = (image.u32(at)?, image.u32(at + 4)?, image.u32(at + 8)?);
                let value = target.wrapping_add(add);
                match kind {
                    0 => break,
                    1 => image.put(place, &value.to_be_bytes())?,
                    4 => image.put(place, &(value as u16).to_be_bytes())?,
                    6 => image.put(place, &((value.wrapping_add(0x8000) >> 16) as u16).to_be_bytes())?,
                    other => return bad(format!("{} uses a variable in an unknown way ({other})", image.name)),
                }
                at += 12;
            }
        }
        image.imports = imports;
    }
    Ok(())
}

/// The number a function is imported by.
pub fn nid(name: &str) -> u32 {
    use sha1::{Digest, Sha1};
    const SUFFIX: [u8; 16] =
        [0x67, 0x59, 0x65, 0x99, 0x04, 0x25, 0x04, 0x90, 0x56, 0x64, 0x27, 0x49, 0x94, 0x89, 0x74, 0x1A];
    let h = Sha1::new().chain_update(name).chain_update(SUFFIX).finalize();
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_file::Header;

    fn segment(kind: u32, vaddr: u32, data: Vec<u8>, mem_size: u32) -> (Header, Vec<u8>) {
        let file_size = data.len() as u32;
        (Header { kind, flags: 5, vaddr, paddr: 0x40, offset: 0, file_size, mem_size }, data)
    }

    #[test]
    fn a_module_is_placed_and_relocated() {
        let mut text = vec![0u8; 0x100];
        text[0x44..0x47].copy_from_slice(b"mod");
        let mut rel = Vec::new();
        for (at, kind, value) in [(0x10u64, 1u32, 0x9000u64), (0x20, 6, 0x9000), (0x22, 4, 0x9000), (0x60, 1, 0x80)] {
            rel.extend(at.to_be_bytes());
            rel.extend([0, 0, 0, 0]);
            rel.extend(kind.to_be_bytes());
            rel.extend(value.to_be_bytes());
        }
        let (headers, data) = [segment(LOAD, 0, text, 0x200), segment(PRX_RELOCATIONS, 0, rel, 0)].into_iter().unzip();
        let elf = Elf { kind: 0xFFA4, entry: 0, headers, data, sections: Vec::new() };
        let m = Image::load("x", &elf, 0x0200_0000).unwrap();
        assert_eq!((m.name.as_str(), m.toc, m.memory.len()), ("mod", 0x0200_0080, 0x200));
        assert_eq!(m.u32(0x0200_0010).unwrap(), 0x0200_9000);
        // Low half 0x9000 is negative, so the high half is one more.
        assert_eq!(m.u32(0x0200_0020).unwrap(), 0x0201_9000);
        assert_eq!(m.pointers, [0x0200_0010, 0x0200_0060]);
        assert!(m.bytes(0x0200_01FF, 2).is_err() && m.u32(0).is_err());
    }

    #[test]
    fn known_import_numbers() {
        assert_eq!(nid("sendto"), 0x9647_570B);
        assert_eq!(nid("recvfrom"), 0x1F95_3B9F);
        assert_eq!(nid("bind"), 0xB0A5_9804);
    }
}
