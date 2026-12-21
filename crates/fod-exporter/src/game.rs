//! What the exporter knows of this one game: its ID, its files, and where each module goes in memory.

use fod_container::edat::Edat;
use fod_container::image::Image;
use fod_container::keys::{Key16, KeySet};
use fod_container::pkg::Pkg;
use fod_container::sfo::Sfo;
use fod_container::{Error, Result, rap, self_file};
use std::io::{Read, Seek};

pub const TITLE_ID: &str = "NPUB30065";
pub const TITLE: &str = "Call of Duty Classic";

/// The multiplayer program and the modules it loads, translated together. Single player is a program of its own, which
/// we leave out.
pub struct Program {
    pub main: &'static str,
    /// Path and the address we give it. The spaces between leave room for each module's own memory.
    pub modules: [(&'static str, u32); 3],
}

pub const MULTIPLAYER: Program = Program {
    main: "USRDIR/CoDmp_PS3.ppu.self",
    modules: [
        ("USRDIR/ui_mp_ps3.sprx", 0x0200_0000),
        ("USRDIR/cgame_mp_ps3.sprx", 0x0240_0000),
        ("USRDIR/game_mp_ps3.sprx", 0x02A0_0000),
    ],
};

/// Files the multiplayer reads as it runs. Executables and the trophies, which only single player has, are not among them.
pub fn is_data(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p == "param.sfo"
        || p == "icon0.png"
        || (p.starts_with("usrdir/") && ![".self", ".sprx", "eboot.bin"].iter().any(|e| p.ends_with(e)))
}

/// The title ID and name in the package.
pub fn identify<R: Read + Seek>(pkg: &mut Pkg<R>) -> Result<(String, String)> {
    let Some(entry) = pkg.find("PARAM.SFO").cloned() else {
        return Err(Error::Format("the package has no PARAM.SFO".into()));
    };
    let sfo = Sfo::parse(&pkg.read_file(&entry)?)?;
    let text = |name| sfo.text(name).unwrap_or("").to_string();
    Ok((text("TITLE_ID"), text("TITLE")))
}

/// Every executable the build needs that the package lacks.
pub fn missing<R: Read + Seek>(pkg: &Pkg<R>) -> Vec<&'static str> {
    std::iter::once(MULTIPLAYER.main)
        .chain(MULTIPLAYER.modules.iter().map(|m| m.0))
        .filter(|path| pkg.find(path).is_none())
        .collect()
}

/// Opens one executable and places it in memory.
pub fn load<R: Read + Seek>(
    pkg: &mut Pkg<R>,
    path: &str,
    base: u32,
    keys: &KeySet,
    licences: &[Key16],
) -> Result<(Image, Vec<u8>)> {
    let Some(entry) = pkg.find(path).cloned() else {
        return Err(Error::Format(format!("the package has no {path}")));
    };
    let sealed = pkg.read_file(&entry)?;
    let elf = self_file::decrypt(&sealed, keys, licences)?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.split('.').next().unwrap_or(name);
    Ok((Image::load(name, &elf, base)?, sealed))
}

/// The whole program: the main image first, then its modules.
pub fn load_program<R: Read + Seek>(pkg: &mut Pkg<R>, keys: &KeySet, licences: &[Key16]) -> Result<Vec<Image>> {
    let mut out: Vec<Image> = vec![load(pkg, MULTIPLAYER.main, 0, keys, licences)?.0];
    for (path, base) in MULTIPLAYER.modules {
        let image = load(pkg, path, base, keys, licences)?.0;
        if let Some(other) = out.iter().find(|o| o.base < image.end() && image.base < o.end()) {
            return Err(Error::Format(format!("{} and {} overlap in memory", other.name, image.name)));
        }
        out.push(image);
    }
    fod_container::image::link(&mut out)?;
    Ok(out)
}

/// The unlock file inside the full game's small package.
pub fn unlock<R: Read + Seek>(pkg: &mut Pkg<R>) -> Result<Edat> {
    let Some(entry) = pkg.entries.iter().find(|e| e.path.to_ascii_lowercase().ends_with(".edat")).cloned() else {
        return Err(Error::Format("this package has no unlock file (EDAT)".into()));
    };
    Edat::parse(&pkg.read_file(&entry)?)
}

/// The content keys of the licence files given.
pub fn licences(keys: &KeySet, raps: &[Vec<u8>]) -> Result<Vec<Key16>> {
    raps.iter().map(|r| rap::klicensee(keys, r)).collect()
}
