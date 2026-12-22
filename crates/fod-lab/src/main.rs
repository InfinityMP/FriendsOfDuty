//! A developer's look into the player's own copy. Never shipped, and it writes no file: what it prints stays on the
//! screen. Nothing of the game is ever written into this repository.
//!
//! `fod-lab <command> [arguments]`, with FOD_PKG, FOD_KEYS and FOD_RAP naming the files (FOD_RAP: several with `;`).

mod native;

use fod_container::image::Image;
use fod_container::keys::KeySet;
use fod_container::pkg::Pkg;
use fod_exporter::game;
use fod_ppu::insn::{Insn, Op, decode};
use std::collections::BTreeMap;
use std::fs::File;

type Any<T> = Result<T, Box<dyn std::error::Error>>;

fn program() -> Any<Vec<Image>> {
    let var = |n: &str| std::env::var(n).map_err(|_| format!("{n} is not set"));
    let keys = KeySet::parse(&std::fs::read_to_string(var("FOD_KEYS")?)?)?;
    let raps = var("FOD_RAP")?.split(';').map(std::fs::read).collect::<Result<Vec<_>, _>>()?;
    let mut pkg = Pkg::open(File::open(var("FOD_PKG")?)?, &keys)?;
    Ok(game::load_program(&mut pkg, &keys, &game::licences(&keys, &raps)?)?)
}

/// The program with every import left to the host, so that the interpreter and the native code meet the same there.
fn unlinked() -> Any<Vec<Image>> {
    let mut images = program()?;
    images.iter_mut().flat_map(|i| &mut i.imports).for_each(|i| i.target = None);
    Ok(images)
}

fn main() -> Any<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["census"] => census(&program()?),
        ["imports"] => {
            for image in program()? {
                println!("module {} entry {:#x} tls {:x?}", image.name, image.entry, image.tls);
                for i in &image.imports {
                    println!("import {} {} {:#010x} {} slot {:#x}", image.name, i.library, i.nid, i.variable, i.slot);
                }
                image.exports.iter().for_each(|e| println!("export {} {:#010x} {:#x}", e.library, e.nid, e.address));
            }
        }
        ["jumps", module, count] => jumps(&program()?, module, count.parse()?),
        ["paks"] => paks()?,
        ["strings", text] => strings(&program()?, text),
        ["compile"] => native::compile(&program()?).map(drop)?,
        ["compare", runs] => native::compare(&unlinked()?, runs.parse()?, false)?,
        ["compare", runs, "exact"] => native::compare(&unlinked()?, runs.parse()?, true)?,
        ["speed"] => native::speed(&program()?)?,
        ["functions"] => functions(&program()?),
        // One program's memory as it is at the start, for a disassembler to read from a pipe.
        ["memory", name] => {
            use std::io::Write;
            let images = program()?;
            let image = images.iter().find(|i| i.name.starts_with(name)).ok_or("no such program")?;
            std::io::stdout().write_all(&image.memory)?;
        }
        // Where every function begins, with the R2 of its program.
        ["starts"] => {
            for image in program()? {
                println!("image {} {:#x} {:#x} {:#x}", image.name, image.base, image.end(), image.toc);
                for s in &image.sections {
                    println!("section {:#x} {:#x} {} {}", s.addr, s.size, s.kind, s.flags);
                }
                for f in fod_ppu::analyze::analyze(&image).functions.values() {
                    let end = f.blocks.iter().map(|b| b.1).max().unwrap_or(f.start);
                    println!("{:#x} {:#x} {:?} {}", f.start, end, f.source, f.import.map_or(-1, |i| i as i64));
                }
            }
        }
        ["bcctr", module, count] => bcctr(&program()?, module, count.parse()?),
        ["dis", at, count] => {
            let at = u32::from_str_radix(at.trim_start_matches("0x"), 16)?;
            let images = program()?;
            let image = images.iter().find(|i| i.is_code(at)).ok_or("no code there")?;
            for i in 0..count.parse()? {
                line(image, at + i * 4);
            }
        }
        // Every place that sets r11 to a number just before a system call.
        ["calls", number] => {
            let want = 0x3960_0000 | number.parse::<u32>()?;
            for image in program()? {
                for s in image.code() {
                    for at in (s.addr..s.addr + s.size).step_by(4).filter(|&a| image.u32(a).ok() == Some(want)) {
                        if (1..12).any(|n| image.u32(at + n * 4).ok() == Some(0x4400_0002)) {
                            println!("{} {at:#x}", image.name);
                        }
                    }
                }
            }
        }
        // Every place a function is called from, and every word of data that is a value.
        ["uses", value] => {
            let v = u32::from_str_radix(value.trim_start_matches("0x"), 16)?;
            for image in program()? {
                for at in (image.base..image.end()).step_by(4) {
                    let raw = image.u32(at).unwrap_or(0);
                    // lwz from the table of addresses, whose place r2 is.
                    let slot = image.toc.wrapping_add_signed((raw as i16).into());
                    if raw >> 16 & 0x1F == 2 && raw >> 26 == 32 && image.is_code(at) && image.u32(slot).ok() == Some(v) {
                        println!("{} {at:#x} takes it from {slot:#x}", image.name);
                    }
                    let call = image.is_code(at) && decode(raw) == Some(Op::b_) && Insn(raw).target(at) == v;
                    if call || raw == v {
                        println!("{} {at:#x} {}", image.name, if call { "calls" } else { "holds" });
                    }
                }
            }
        }
        ["find", ref words @ ..] if !words.is_empty() => {
            let words = words.iter().map(|w| u32::from_str_radix(w, 16)).collect::<Result<Vec<_>, _>>()?;
            for image in program()? {
                let same = |at: u32| words.iter().zip((at..).step_by(4)).all(|(&w, at)| image.u32(at).is_ok_and(|v| v == w));
                for at in (image.base..image.end()).step_by(4).filter(|&at| same(at)) {
                    println!("{} {at:#x}", image.name);
                }
            }
        }
        ["words", at, count] => {
            let at = u32::from_str_radix(at.trim_start_matches("0x"), 16)?;
            let images = program()?;
            let image = images.iter().find(|i| (i.base..i.end()).contains(&at)).ok_or("no program there")?;
            for row in (0..count.parse::<u32>()?).step_by(8).map(|n| at + n * 4) {
                let words: Vec<_> = (0..8).map(|n| image.u32(row + n * 4).unwrap_or(0)).collect();
                let text = words.iter().flat_map(|w| w.to_be_bytes());
                let text: String = text.map(|b| if b.is_ascii_graphic() || b == 32 { b as char } else { '.' }).collect();
                println!("{row:08x} {} {text}", words.iter().map(|w| format!("{w:08x}")).collect::<Vec<_>>().join(" "));
            }
        }
        _ => return Err(
            "compile · compare <runs> · speed · census · functions · bcctr <module> <count> · dis <address> <count> · words <address> <count> · find <word>…"
                .into(),
        ),
    }
    Ok(())
}

fn line(image: &Image, at: u32) {
    let raw = image.u32(at).unwrap_or(0);
    let i = Insn(raw);
    let what = match decode(raw) {
        None => "?".into(),
        Some(op @ (Op::b_ | Op::bc)) => format!("{op:?} {:#x} (bo {} bi {})", i.target(at), i.rd(), i.ra()),
        Some(op) => format!("{op:?} {},{},{} simm {:#x}", i.rd(), i.ra(), i.rb(), i.simm()),
    };
    // What a load from the program's table finds, and the text it leads to.
    let mut note = String::new();
    if i.ra() == 2 && matches!(decode(raw), Some(Op::lwz)) {
        let v = image.u32(image.toc.wrapping_add_signed(i.simm() as i32)).unwrap_or(0);
        let text: String = (v..v + 48)
            .map_while(|a| image.u32(a & !3).ok().map(|w| w.to_be_bytes()[(a & 3) as usize]))
            .take_while(|b| (32..127).contains(b))
            .map(char::from)
            .collect();
        note = format!(" ; {v:#x} {text}");
    }
    println!("{at:08x} {raw:08x} {what}{note}");
}

/// Which instructions the code sections have, and the words that are none.
fn census(images: &[Image]) {
    let mut all: BTreeMap<Op, u32> = BTreeMap::new();
    for image in images {
        println!(
            "{} {:#x}..{:#x} toc {:#x} entry {:#x} imports {}",
            image.name,
            image.base,
            image.end(),
            image.toc,
            image.entry,
            image.imports.len()
        );
        for s in image.code() {
            let (mut known, mut zero, mut unknown) = (0, 0, Vec::new());
            for at in (s.addr..s.addr + s.size).step_by(4) {
                match image.u32(at).unwrap_or(0) {
                    0 => zero += 1,
                    raw => match decode(raw) {
                        Some(op) => {
                            known += 1;
                            *all.entry(op).or_default() += 1;
                        }
                        None => unknown.push(at),
                    },
                }
            }
            println!(
                "  code {:#x}+{:#x}: {known} known, {zero} zero, {} unknown {:x?}",
                s.addr,
                s.size,
                unknown.len(),
                &unknown[..unknown.len().min(12)]
            );
        }
    }
    for v in images.iter().flat_map(|i| &i.imports).filter(|i| i.variable) {
        println!("variable {} {:#010x} at {:#x}", v.library, v.nid, v.slot);
    }
    let list: Vec<_> = all.iter().map(|(op, n)| format!("{}:{n}", op.name())).collect();
    println!("{} instructions: {}", all.len(), list.join(" "));
}

/// The code before computed jumps, to see how this compiler writes its jump tables.
fn bcctr(images: &[Image], module: &str, count: usize) {
    for image in images.iter().filter(|i| i.name.contains(module)) {
        let text = image.code().max_by_key(|s| s.size).copied();
        let Some(text) = text else { continue };
        let jumps = (text.addr..text.addr + text.size).step_by(4).filter(|&a| image.u32(a).ok() == Some(0x4E80_0420));
        for at in jumps.take(count) {
            println!("--");
            for a in (at - 60..=at).step_by(4) {
                line(image, a);
            }
        }
    }
}

/// The analyser's findings, and the system calls the code makes.
fn functions(images: &[Image]) {
    for image in images {
        let t = std::time::Instant::now();
        let a = fod_ppu::analyze::analyze(image);
        let mut by: BTreeMap<_, usize> = BTreeMap::new();
        a.functions.values().for_each(|f| *by.entry(f.source).or_default() += 1);
        let tables: usize = a.functions.values().map(|f| f.tables.len()).sum();
        let entries: usize = a.functions.values().flat_map(|f| f.tables.values()).map(|t| t.targets.len()).sum();
        let imports = a.functions.values().filter(|f| f.import.is_some()).count();
        println!(
            "{}: {} functions {by:?}, {} instructions, {tables} tables ({entries} entries), {} indirect tails, {imports} import stubs, {:?}",
            image.name,
            a.functions.len(),
            a.instructions,
            a.indirect_tails.len(),
            t.elapsed()
        );
        let words = |r: &[(u32, u32)]| r.iter().map(|u| (u.1 - u.0) / 4).sum::<u32>();
        println!(
            "  problems {}, unreached {} ({} words), data {} ({} words)",
            a.problems.len(),
            a.unreached.len(),
            words(&a.unreached),
            a.data.len(),
            words(&a.data)
        );
        let real: Vec<_> = a
            .indirect_tails
            .iter()
            .filter(|&&t| !a.functions.range(..=t).next_back().is_some_and(|f| f.1.import.is_some()))
            .collect();
        println!("  indirect tails that are no import: {real:x?}");
        a.problems.iter().take(12).for_each(|p| println!("    {:#x} {}", p.at, p.what));
        a.data.iter().take(24).for_each(|u| println!("    {:#x}..{:#x}", u.0, u.1));
        let mut calls: BTreeMap<String, usize> = BTreeMap::new();
        for b in a.functions.values().flat_map(|f| &f.blocks) {
            for at in (b.0..b.1).step_by(4).filter(|&at| image.u32(at).ok() == Some(0x4400_0002)) {
                let n = (b.0..at).step_by(4).rev().find_map(|x| {
                    let w = image.u32(x).ok()?;
                    (w >> 16 == 0x3960).then_some((w & 0xFFFF).to_string())
                });
                *calls.entry(n.unwrap_or("?".into())).or_default() += 1;
            }
        }
        if !calls.is_empty() {
            println!("  system calls {calls:?}");
        }
    }
}
/// Functions only known by a jump: who jumps, and how far from its own start.
fn jumps(images: &[Image], module: &str, count: usize) {
    use fod_ppu::analyze::{Source, analyze};
    for image in images.iter().filter(|i| i.name.contains(module)) {
        let a = analyze(image);
        let mut from: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for f in a.functions.values() {
            f.leaves_to.iter().for_each(|&t| from.entry(t).or_default().push(f.start));
        }
        let list: Vec<_> = a.functions.values().filter(|f| f.source == Source::Jump).collect();
        println!("{} jump functions", list.len());
        for f in list.iter().step_by((list.len() / count).max(1)) {
            let before = a.functions.range(..f.start).next_back().map(|p| (p.0, p.1.source));
            println!("{:#x} from {:x?} previous {:x?} blocks {}", f.start, from.get(&f.start), before, f.blocks.len());
        }
    }
}
/// Text in the programs that has `text` in it.
fn strings(images: &[Image], text: &str) {
    for image in images {
        let mut at = image.base;
        for bytes in image.memory.split(|&b| b == 0) {
            if let Ok(s) = std::str::from_utf8(bytes)
                && s.len() < 200
                && s.to_ascii_lowercase().contains(text)
            {
                println!("{} {at:#x}: {s:?}", image.name);
            }
            at += bytes.len() as u32 + 1;
        }
    }
}

/// What the game's archives (pk3, that is zip) hold, by folder, and the maps' names. Only the lists are read.
fn paks() -> Any<()> {
    let keys = KeySet::parse(&std::fs::read_to_string(std::env::var("FOD_KEYS")?)?)?;
    let mut pkg = Pkg::open(File::open(std::env::var("FOD_PKG")?)?, &keys)?;
    for e in pkg.entries.clone() {
        println!("{:>11} {}", e.size, e.path);
        if !e.path.ends_with(".pk3") {
            continue;
        }
        let b = pkg.read_file(&e)?;
        let le = |at: usize, n: usize| b[at..at + n].iter().rev().fold(0usize, |v, &x| v << 8 | x as usize);
        let end = b.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or("no zip")?;
        let (mut at, mut sizes, mut maps) = (le(end + 16, 4), BTreeMap::<String, (usize, usize)>::new(), Vec::new());
        for _ in 0..le(end + 10, 2) {
            let name = String::from_utf8_lossy(&b[at + 46..][..le(at + 28, 2)]).to_ascii_lowercase();
            let folder = name.split('/').take(name.matches('/').count().min(2)).collect::<Vec<_>>().join("/");
            let s = sizes.entry(folder).or_default();
            *s = (s.0 + 1, s.1 + le(at + 20, 4));
            if name.ends_with(".bsp") {
                maps.push(name);
            }
            at += 46 + le(at + 28, 2) + le(at + 30, 2) + le(at + 32, 2);
        }
        let mut list: Vec<_> = sizes.into_iter().collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.1.1));
        list.iter().take(45).for_each(|(f, (n, s))| println!("      {:>7} KB {n:>5} {f}", s / 1024));
        println!("      maps: {maps:?}");
    }
    Ok(())
}
