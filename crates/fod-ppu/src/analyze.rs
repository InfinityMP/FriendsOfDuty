//! Finds the functions of a program or module.
//!
//! Function descriptors and calls say where functions begin: this compiler writes a descriptor for every function, so
//! that list is whole. Each function is then walked from its start, up to where the next begins. A jump into the middle
//! of another function makes that place a function of its own.
//!
//! What no walk reaches is looked at last. It is padding, code that cannot be reached, or data between functions. The
//! result accounts for every word of the code sections; [`Analysis::complete`] says whether any was left over.

use crate::insn::{Insn, Op, decode};
use fod_container::image::Image;
use fod_container::self_file::Section;
use std::collections::{BTreeMap, BTreeSet};

/// How a function was found, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// A function descriptor names it.
    Descriptor,
    /// Something calls it.
    Call,
    /// Another function jumps into it: a piece of code two functions share.
    Jump,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// Address of the first entry.
    pub at: u32,
    /// The jump's targets, by index.
    pub targets: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub start: u32,
    pub source: Source,
    /// Straight runs of code, `start..end`, in order of address.
    pub blocks: Vec<(u32, u32)>,
    /// Jump tables, by the address of the computed jump.
    pub tables: BTreeMap<u32, Table>,
    /// The import this function only passes on to (index into [`Image::imports`]).
    pub import: Option<usize>,
    /// Runs into, or jumps to, these other functions.
    pub leaves_to: BTreeSet<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub at: u32,
    pub what: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub functions: BTreeMap<u32, Function>,
    /// Descriptor address to the function it names.
    pub descriptors: BTreeMap<u32, u32>,
    pub problems: Vec<Problem>,
    /// Code nothing leads to. It is not translated; if it is ever reached after all, the interpreter runs it.
    pub unreached: Vec<(u32, u32)>,
    /// Data between functions.
    pub data: Vec<(u32, u32)>,
    /// Computed jumps that are no jump table: calls through a pointer in tail position.
    pub indirect_tails: Vec<u32>,
    pub instructions: usize,
}

const NOP: u32 = 0x6000_0000;

struct Walk {
    function: Function,
    calls: Vec<u32>,
    problems: Vec<Problem>,
    indirect_tails: Vec<u32>,
}

pub fn analyze(image: &Image) -> Analysis {
    let descriptors = descriptors(image);
    let mut starts: BTreeMap<u32, Source> = descriptors.values().map(|&f| (f, Source::Descriptor)).collect();
    let imports: BTreeMap<u32, usize> =
        image.imports.iter().enumerate().filter(|(_, i)| !i.variable).map(|(n, i)| (i.slot, n)).collect();
    let mut done: BTreeMap<u32, Walk> = BTreeMap::new();
    let mut found: Vec<(u32, Source)> = Vec::new();
    loop {
        for start in starts.keys().copied().filter(|s| !done.contains_key(s)).collect::<Vec<_>>() {
            let w = walk(image, start, &starts, &imports);
            found.extend(w.calls.iter().map(|&a| (a, Source::Call)));
            done.insert(start, w);
        }
        // Calls first: only when they give nothing new is a jump out of a function what it seems.
        if found.iter().all(|f| starts.contains_key(&f.0)) {
            found.extend(done.values().flat_map(|w| &w.function.leaves_to).map(|&a| (a, Source::Jump)));
        }
        let fresh: BTreeSet<u32> = found.iter().map(|f| f.0).filter(|a| !starts.contains_key(a)).collect();
        for (at, source) in found.drain(..) {
            let known = starts.entry(at).or_insert(source);
            *known = source.min(*known);
        }
        if fresh.is_empty() {
            break;
        }
        // Forget what ran over one of the new starts.
        done.retain(|&start, w| {
            let end = w.function.blocks.iter().map(|b| b.1).max().unwrap_or(start).max(start + 1);
            fresh.range(start + 1..end).next().is_none()
        });
    }
    let mut out = Analysis { descriptors, ..Default::default() };
    for (start, w) in done {
        out.problems.extend(w.problems);
        out.indirect_tails.extend(w.indirect_tails);
        out.functions.insert(start, Function { source: starts[&start], ..w.function });
    }
    for (from, to) in holes(image, out.functions.values()) {
        let code = (from..to).step_by(4).all(|at| decode(image.u32(at).unwrap_or(0)).is_some());
        if code { &mut out.unreached } else { &mut out.data }.push((from, to));
    }
    out.instructions = out.functions.values().flat_map(|f| &f.blocks).map(|b| ((b.1 - b.0) / 4) as usize).sum();
    out.problems.sort_by_key(|p| p.at);
    out.problems.dedup();
    out
}

/// A descriptor is two words: a code address, and this image's TOC.
fn descriptors(image: &Image) -> BTreeMap<u32, u32> {
    let mut out = BTreeMap::new();
    let mut take = |at: u32| {
        let (code, toc) = (image.u32(at).unwrap_or(0), image.u32(at.wrapping_add(4)).unwrap_or(0));
        if toc == image.toc && code % 4 == 0 && image.is_code(code) {
            out.insert(at, code);
        }
    };
    if image.pointers.is_empty() {
        for s in image.sections.iter().filter(|s| !s.is_code() && s.kind == 1) {
            (s.addr..s.addr + s.size.saturating_sub(4)).step_by(4).for_each(&mut take);
        }
    } else {
        image.pointers.iter().copied().for_each(&mut take);
    }
    // Functions written by hand carry theirs in front of them, in the code, and have no TOC.
    for s in image.code() {
        for at in (s.addr..s.addr + s.size.saturating_sub(8)).step_by(4) {
            let code = at + 8;
            if image.u32(at).ok() == Some(code) && image.u32(at + 4).ok() == Some(0) {
                out.insert(at, code);
            }
        }
    }
    out
}

fn walk(image: &Image, start: u32, starts: &BTreeMap<u32, Source>, imports: &BTreeMap<u32, usize>) -> Walk {
    let section = image.code().find(|s| s.contains(start)).copied();
    let mut w = Walk {
        function: Function {
            start,
            source: Source::Jump,
            blocks: Vec::new(),
            tables: BTreeMap::new(),
            import: import_stub(image, start).and_then(|slot| imports.get(&slot).copied()),
            leaves_to: BTreeSet::new(),
        },
        calls: Vec::new(),
        problems: Vec::new(),
        indirect_tails: Vec::new(),
    };
    let Some(section) = section else {
        w.problems.push(Problem { at: start, what: "a function outside the code" });
        return w;
    };
    // The function's room: up to the next known start.
    let limit = starts.range(start + 1..).next().map_or(section.addr + section.size, |(&a, _)| a);
    let limit = limit.min(section.addr + section.size);
    let mut heads = BTreeSet::from([start]);
    let mut todo = vec![start];
    let mut ends: BTreeMap<u32, u32> = BTreeMap::new();
    while let Some(head) = todo.pop() {
        let mut at = head;
        let mut go = |w: &mut Walk, target: u32| {
            if target >= start && target < limit {
                if heads.insert(target) {
                    todo.push(target);
                }
            } else if image.is_code(target) {
                w.function.leaves_to.insert(target);
            } else {
                w.problems.push(Problem { at: target, what: "a jump out of the code" });
            }
        };
        loop {
            if at >= limit {
                // Runs into the next function (or the end of the code).
                go(&mut w, at);
                break;
            }
            let raw = image.u32(at).unwrap_or(0);
            let Some(op) = decode(raw) else {
                w.problems.push(Problem { at, what: "not an instruction" });
                break;
            };
            let i = Insn(raw);
            let next = at + 4;
            let ends_here = match op {
                Op::b_ if i.lk() => {
                    w.calls.push(i.target(at));
                    false
                }
                Op::b_ => {
                    go(&mut w, i.target(at));
                    true
                }
                Op::bc => {
                    if i.lk() {
                        w.calls.push(i.target(at));
                    } else {
                        go(&mut w, i.target(at));
                    }
                    if !i.always() {
                        go(&mut w, next);
                    }
                    true
                }
                // A call through LR, which the C library parts use: it comes back.
                Op::bclr if i.lk() => false,
                Op::bclr => {
                    if !i.always() {
                        go(&mut w, next);
                    }
                    true
                }
                Op::bcctr if i.lk() => false,
                Op::bcctr => {
                    match table(image, at, start, &section) {
                        Some(t) => {
                            t.targets.iter().for_each(|&a| go(&mut w, a));
                            w.function.tables.insert(at, t);
                        }
                        None => w.indirect_tails.push(at),
                    }
                    if !i.always() {
                        go(&mut w, next);
                    }
                    true
                }
                _ => false,
            };
            at = next;
            if ends_here {
                break;
            }
        }
        ends.insert(head, at);
    }
    // Cut each run where another begins.
    for (&head, &end) in &ends {
        let next = ends.range(head + 1..).next().map_or(end, |(&n, _)| n.min(end));
        if next > head {
            w.function.blocks.push((head, next));
        }
    }
    w
}

/// The jump table of the computed jump at `at`, in the one form this compiler writes:
/// `lwz T,x(r2); rldic I,i,2; lwzx O,I,T; extsw O,O; add D,O,T; mtctr D; bctr`, with the entries relative to the table.
fn table(image: &Image, at: u32, start: u32, section: &Section) -> Option<Table> {
    let lowest = start.max(at.saturating_sub(160));
    // The instruction before `from` that last wrote `reg`, in straight order.
    let writer = |reg: usize, from: u32| {
        (lowest..from).rev().step_by(1).filter(|a| a % 4 == 0).find_map(|a| {
            let raw = image.u32(a).ok()?;
            let op = decode(raw)?;
            (written(op, Insn(raw)) == Some(reg)).then_some((a, op, Insn(raw)))
        })
    };
    let set = (lowest..at).rev().filter(|a| a % 4 == 0).find_map(|a| {
        let i = Insn(image.u32(a).ok()?);
        (decode(i.0) == Some(Op::mtspr) && i.spr() == 9).then_some((a, i.rd()))
    })?;
    let (add_at, Op::add, add) = writer(set.1, set.0)? else {
        return None;
    };
    let toc_word = |i: Insn| image.u32(image.toc.wrapping_add(i.simm() as u32)).ok();
    // One side of the sum is the entry, the other the table.
    let (load_at, load, base) =
        [(add.ra(), add.rb()), (add.rb(), add.ra())].into_iter().find_map(|(entry, base)| {
            let (mut a, mut op, mut i) = writer(entry, add_at)?;
            if op == Op::extsw {
                (a, op, i) = writer(i.rd(), a)?;
            }
            match op {
                Op::lwzx | Op::lwax if i.ra() == base || i.rb() == base => Some((a, op, base)),
                Op::lwz if i.simm() == 0 && i.ra() != 2 => Some((a, op, base)),
                _ => None,
            }
        })?;
    // Code that was not optimised loads the table's address again after the entry.
    let base_from = if load == Op::lwz { add_at } else { load_at };
    let table = match writer(base, base_from) {
        Some((_, Op::lwz, i)) if i.ra() == 2 => toc_word(i)?,
        // The table's address was loaded before a loop. The compiler puts the table right after the jump.
        _ if load != Op::lwz => at + 4,
        _ => return None,
    };
    if !section.contains(table) || table % 4 != 0 {
        return None;
    }
    // It ends where the first code it leads to begins, or at an entry that leads nowhere.
    let mut end = section.addr + section.size;
    let mut targets = Vec::new();
    let mut entry = table;
    while entry < end {
        let target = table.wrapping_add(image.u32(entry).ok()?);
        if target % 4 != 0 || !section.contains(target) || decode(image.u32(target).ok()?).is_none() {
            break;
        }
        if target > table {
            end = end.min(target);
        }
        targets.push(target);
        entry += 4;
    }
    (!targets.is_empty()).then_some(Table { at: table, targets })
}

/// The general register an instruction writes, for the instructions around a jump table.
fn written(op: Op, i: Insn) -> Option<usize> {
    use Op::*;
    match op {
        lwz | lbz | lhz | lha | ld | lwa | lwzx | lwax | lbzx | lhzx | lhax | ldx | addi | addis | addic | mulli
        | subfic | add | subf | neg | mullw | mulld | mfspr | mfcr | divw | divwu | addze => Some(i.rd()),
        ori | oris | xori | xoris | andi_rc | andis_rc | and | or | xor | nor | andc | rlwinm | rlwimi | rlwnm
        | rldicl | rldicr | rldic | rldimi | extsw | extsh | extsb | slw | srw | sraw | srawi | sradi | sld | srd
        | cntlzw => Some(i.ra()),
        _ => None,
    }
}

/// If the function at `at` only passes on to an import, the slot it reads.
fn import_stub(image: &Image, at: u32) -> Option<u32> {
    let mut w = [0u32; 8];
    for (i, w) in w.iter_mut().enumerate() {
        *w = image.u32(at + i as u32 * 4).ok()?;
    }
    let fixed = w[0] == 0x3980_0000 // li r12,0
        && w[1] >> 16 == 0x658C // oris r12,r12,high
        && w[2] >> 16 == 0x818C // lwz r12,low(r12)
        && w[3] == 0xF841_0028 // std r2,40(r1)
        && w[4] == 0x800C_0000 // lwz r0,0(r12)
        && w[5] == 0x804C_0004 // lwz r2,4(r12)
        && w[6] == 0x7C09_03A6 // mtctr r0
        && w[7] == 0x4E80_0420; // bctr
    fixed.then(|| (w[1] << 16).wrapping_add(w[2] as u16 as i16 as u32))
}

/// The parts of the code sections that no function covers, padding at their ends cut off.
fn holes<'a>(image: &Image, functions: impl Iterator<Item = &'a Function>) -> Vec<(u32, u32)> {
    let mut used: Vec<(u32, u32)> = Vec::new();
    for f in functions {
        used.extend(&f.blocks);
        used.extend(f.tables.values().map(|t| (t.at, t.at + t.targets.len() as u32 * 4)));
    }
    used.sort_unstable();
    let mut out = Vec::new();
    for s in image.code() {
        let (mut at, end) = (s.addr, s.addr + s.size);
        let from = used.partition_point(|u| u.1 <= s.addr);
        for &(a, b) in used[from..].iter().take_while(|u| u.0 < end).chain([&(end, end)]) {
            let padding = |x: u32| matches!(image.u32(x), Ok(0 | NOP));
            while at < a && padding(at) {
                at += 4;
            }
            let mut stop = a;
            while stop > at && padding(stop - 4) {
                stop -= 4;
            }
            if at < stop {
                out.push((at, stop));
            }
            at = at.max(b);
        }
    }
    out
}

impl Analysis {
    /// Whether every word of code is accounted for, and every jump leads somewhere.
    pub fn complete(&self) -> bool {
        self.problems.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLR: u32 = 0x4E80_0020;

    /// Code at 0x10000, one descriptor to its start, a TOC word that points at `toc_word`.
    fn image(code: &[u32], toc_word: u32) -> Image {
        let mut memory = Vec::new();
        code.iter().for_each(|w| memory.extend(w.to_be_bytes()));
        let size = memory.len() as u32;
        memory.resize(0x1000, 0);
        for w in [0x1_0000, 0x1_1100, toc_word] {
            memory.extend(u32::to_be_bytes(w));
        }
        memory.resize(0x1200, 0);
        memory[0x1100..0x1104].copy_from_slice(&toc_word.to_be_bytes());
        Image {
            name: "t".into(),
            base: 0x1_0000,
            memory,
            entry: 0x1_1000,
            toc: 0x1_1100,
            sections: vec![
                Section { kind: 1, flags: 6, addr: 0x1_0000, size },
                Section { kind: 1, flags: 3, addr: 0x1_1000, size: 8 },
            ],
            imports: Vec::new(),
            exports: Vec::new(),
            pointers: Vec::new(),
            tls: None,
        }
    }

    #[test]
    fn calls_loops_and_padding() {
        let code = [
            0x4800_0015, // bl +0x14
            0x2C03_0000, // cmpwi r3,0
            0x4082_FFF8, // bne -8
            BLR,
            NOP,
            0x3860_0001, // li r3,1
            BLR,
            0,
            0x3860_0002, // li r3,2: nobody calls this
            BLR,
        ];
        let a = analyze(&image(&code, 0));
        let found: Vec<_> = a.functions.values().map(|f| (f.start, f.source)).collect();
        assert_eq!(found, [(0x1_0000, Source::Descriptor), (0x1_0014, Source::Call)]);
        assert_eq!(a.unreached, [(0x1_0020, 0x1_0028)]);
        assert_eq!(a.functions[&0x1_0000].blocks, [(0x1_0000, 0x1_000C), (0x1_000C, 0x1_0010)]);
        assert!(a.complete(), "{a:?}");
    }

    #[test]
    fn a_call_through_lr_comes_back() {
        // blrl, li r3,1, blr
        let a = analyze(&image(&[0x4E80_0021, 0x3860_0001, BLR], 0));
        assert_eq!(a.functions[&0x1_0000].blocks, [(0x1_0000, 0x1_000C)]);
        assert!(a.complete() && a.unreached.is_empty(), "{a:?}");
    }

    #[test]
    fn a_descriptor_in_the_code() {
        // blr, then a descriptor and its function, which nothing calls by name
        let a = analyze(&image(&[BLR, 0x1_000C, 0, 0x3860_0001, BLR], 0));
        assert_eq!(a.descriptors[&0x1_0004], 0x1_000C);
        assert_eq!(a.functions[&0x1_000C].blocks, [(0x1_000C, 0x1_0014)]);
        assert!(a.complete(), "{a:?}");
    }

    #[test]
    fn a_jump_table_in_the_code() {
        let code = [
            0x8162_0000, // lwz r11,0(r2)
            0x7809_1788, // rldic r9,r0,2,30
            0x7C09_582E, // lwzx r0,r9,r11
            0x7C00_07B4, // extsw r0,r0
            0x7C00_5A14, // add r0,r0,r11
            0x7C09_03A6, // mtctr r0
            0x4E80_0420, // bctr
            0x0000_0008, // table at 0x1001C: entry 0 -> 0x10024
            0x0000_000C, // entry 1 -> 0x10028
            BLR,
            BLR,
        ];
        let a = analyze(&image(&code, 0x1_001C));
        let f = &a.functions[&0x1_0000];
        assert_eq!(f.tables[&0x1_0018], Table { at: 0x1_001C, targets: vec![0x1_0024, 0x1_0028] });
        assert!(a.complete() && a.functions.len() == 1 && a.indirect_tails.is_empty(), "{a:?}");
    }

    #[test]
    fn what_makes_no_sense_is_reported() {
        let a = analyze(&image(&[0x3860_0001, 0xFFFF_FFC0 & 0x03FF_FFFF, BLR], 0));
        assert!(!a.complete());
        assert_eq!(a.problems[0], Problem { at: 0x1_0004, what: "not an instruction" });
    }
}
