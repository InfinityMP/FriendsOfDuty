//! United Offensive: what its multiplayer adds to the game, taken from the player's own copy for the PC.
//!
//! The PC's archives are only read. What the multiplayer needs of them goes, still packed, into one archive of ours
//! beside the console's files, which the game is shown only when United Offensive is played. The single player's part
//! stays out, and so does whatever would hide something the console made for itself: its menus, its settings.

use crate::build::{self, FileRecord, Folders, hex, io};
use crate::report::{self, Failure, Format, Reporter};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The archive we make, below `game/`. It is no part of the console's own folder: the game finds it only when told to.
pub const ARCHIVE: &str = "uo/pakuo.pk3";
/// Raised when the archive would be made differently, so that the next setup makes it again.
const RULES: u32 = 1;

/// The archives of the last official version, by SHA-256.
const KNOWN: [&str; 8] = [
    "55c99e2c77e12e2fff10d4df09596d14340fddc0f88e0e61a4375f298ea77731",
    "d7a8684d05019c7d1614a5b439808879bcdc456de8fb439443f1e2124a6dcac3",
    "2d72e35df8f9f999dffe715a1a78b3345710bd82c4d2d903a1f7a3ff3a482b84",
    "d16dc9a29ede6d6f887c0fcad3d0b7c5974ae2afc2de0cb87789e77e7f193104",
    "f9e85eefc13c30e6edba9c63820dda013c212b7e83e9429237db02b529a4af06",
    "0404829033a01aa9914b5b95a9029fa67e85e73c10422eb27ae37f753f2e4a9c",
    "3d03816e18c460cfd4d4a9c70d04fa959f69953d4afd57317332e289255b71c2",
    "38fa7e0813fb3d82c51a2809ac85ec059ef0673478a31bd237d466521bc200b0",
];

/// What the archive in the folder was made from, kept in the manifest.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub rules: u32,
    /// SHA-256 of the console's package: some files are made of both.
    pub package: String,
    /// SHA-256 of each of the player's archives, by name.
    pub archives: BTreeMap<String, String>,
    pub file: FileRecord,
}

fn wrong(code: &'static str, text: impl Into<String>) -> Failure {
    Failure::input("uo", code, text)
}

/// `pakuo00.pk3` and the like: the official ones only. The one with `lowres` holds smaller pictures of the same things,
/// and players' own mods live in the same folder under any other name.
fn is_numbered(name: &str) -> bool {
    let number = name.strip_prefix("pakuo").and_then(|n| n.strip_suffix(".pk3"));
    number.is_some_and(|n| n.len() == 2 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `localized_english_pakuo00.pk3`, or another language's.
fn is_localized(name: &str) -> bool {
    let rest = name.strip_prefix("localized_").and_then(|n| n.split_once('_'));
    rest.is_some_and(|(language, pack)| !language.is_empty() && is_numbered(pack))
}

/// The official archives in the folder of the PC's game, or in its `uo` folder. The first count least.
pub fn find(folder: &Path) -> Result<Vec<PathBuf>, Failure> {
    let list = |folder: &Path| -> Vec<(String, PathBuf)> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut all: Vec<_> =
            entries.map(|e| (e.file_name().to_string_lossy().to_ascii_lowercase(), e.path())).collect();
        all.sort();
        all
    };
    let here = list(folder);
    let inside = here.iter().find(|(n, p)| n == "uo" && p.is_dir()).map(|(_, p)| list(p));
    let all = if here.iter().any(|(n, _)| is_numbered(n)) { here } else { inside.unwrap_or_default() };
    let of = |which: fn(&str) -> bool| all.iter().filter(move |(n, p)| which(n) && p.is_file());
    if of(is_numbered).next().is_none() {
        let text =
            format!("{} has no United Offensive: there is no uo folder with pakuo00.pk3 in it", folder.display());
        return Err(wrong("no-uo", text));
    }
    if let Some(n) = (0..5).find(|n| !of(is_numbered).any(|(name, _)| *name == format!("pakuo{n:02}.pk3"))) {
        return Err(wrong("incomplete-uo", format!("{} has no pakuo{n:02}.pk3: it is not whole", folder.display())));
    }
    if of(is_localized).next().is_none() {
        let text = format!("{} has no localized_english_pakuo00.pk3: it is not whole", folder.display());
        return Err(wrong("incomplete-uo", text));
    }
    Ok(of(is_localized).chain(of(is_numbered)).map(|(_, p)| p.clone()).collect())
}

/// Adds United Offensive to a finished setup and reports it. Returns the exit code.
pub fn run(from: &Path, out: &Path, format: Format, stdout: Box<dyn Write + Send>) -> u8 {
    build::guarded(out, format, &report::UO, stdout, |f, r| steps(&find(from)?, f, r))
}

pub(crate) fn steps(archives: &[PathBuf], f: &Folders, r: &Reporter) -> Result<(), Failure> {
    r.step("uo-verify");
    let none = || Failure {
        exit: 12,
        code: "no-build",
        input: None,
        text: "the game itself is not set up in this folder yet".into(),
    };
    let manifest = build::read_manifest(f).filter(|m| m.files.contains_key(build::IMAGE)).ok_or_else(none)?;
    let hashes = hash_all(archives, r)?;
    if let Some(name) = hashes.iter().find(|(_, h)| !KNOWN.contains(&h.as_str())).map(|(n, _)| n) {
        let text = format!("this release of United Offensive was never tested ({name} is not one we know)");
        r.warning("unknown-uo", &text);
    }
    let target = f.game.join(ARCHIVE);
    let same = manifest.uo.as_ref().is_some_and(|u| {
        (u.rules, &u.package, &u.archives) == (RULES, &manifest.package, &hashes)
            && std::fs::metadata(&target).is_ok_and(|m| m.len() == u.file.size)
    });
    r.step("uo-pack");
    if same {
        return Ok(());
    }
    let part = f.work.join("uo.part");
    pack(archives, f, &part, r)?;
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder).map_err(io(folder))?;
    }
    let mut hasher = Sha256::new();
    let size = File::open(&part).and_then(|mut p| std::io::copy(&mut p, &mut hasher)).map_err(io(&part))?;
    std::fs::rename(&part, &target).map_err(io(&target))?;
    let file = FileRecord { size, sha256: hex(&hasher.finalize()) };
    let uo = Record { rules: RULES, package: manifest.package.clone(), archives: hashes, file };
    build::save_manifest(f, &build::Manifest { uo: Some(uo), ..manifest })
}

fn unreadable(path: &Path) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |e| wrong("unreadable", format!("{}: {e}", path.display()))
}

fn damaged(path: &Path) -> impl Fn(zip::result::ZipError) -> Failure + '_ {
    move |e| wrong("damaged-uo", format!("{} is damaged: {e}", path.display()))
}

fn hash_all(archives: &[PathBuf], r: &Reporter) -> Result<BTreeMap<String, String>, Failure> {
    let sizes = archives.iter().map(|p| p.metadata().map(|m| m.len()).map_err(unreadable(p)));
    let total: u64 = sizes.collect::<Result<Vec<_>, _>>()?.iter().sum();
    let (mut out, mut done, mut piece) = (BTreeMap::new(), 0, vec![0; 1 << 20]);
    for path in archives {
        let (mut file, mut hasher) = (File::open(path).map_err(unreadable(path))?, Sha256::new());
        loop {
            let n = file.read(&mut piece).map_err(unreadable(path))?;
            if n == 0 {
                break;
            }
            hasher.update(&piece[..n]);
            done += n as u64;
            r.progress(done, total, "bytes");
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        out.insert(name, hex(&hasher.finalize()));
    }
    Ok(out)
}

type Archive = ZipArchive<BufReader<File>>;

fn open(path: &Path) -> Result<Archive, Failure> {
    let file = File::open(path).map_err(unreadable(path))?;
    ZipArchive::new(BufReader::new(file)).map_err(damaged(path))
}

/// The console's archives, by the name the game knows a file under. As in the game, `pak_ps3` counts more than `pak`.
struct Console(Vec<(PathBuf, Archive)>);

impl Console {
    fn open(f: &Folders) -> Result<Self, Failure> {
        let folder = f.game.join("USRDIR").join("main");
        let paths = ["pak_ps3.pk3", "pak.pk3"].map(|n| folder.join(n));
        let there = paths.into_iter().filter(|p| p.is_file());
        Ok(Self(there.map(|p| open(&p).map(|a| (p, a))).collect::<Result<_, _>>()?))
    }

    fn text(&mut self, name: &str) -> Result<Option<String>, Failure> {
        for (path, archive) in &mut self.0 {
            for index in 0..archive.len() {
                let is = archive.by_index_raw(index).and_then(|f| f.name().map(|n| known_as(&n) == name));
                if is.map_err(damaged(path))? {
                    return text(archive, index).map(Some).map_err(damaged(path));
                }
            }
        }
        Ok(None)
    }
}

/// The game knows no case, and one kind of slash.
fn known_as(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// The game's texts are in the PC's Latin letters; each byte is one, and goes back as the same byte.
fn text(archive: &mut Archive, index: usize) -> zip::result::ZipResult<String> {
    let mut bytes = Vec::new();
    archive.by_index(index)?.read_to_end(&mut bytes)?;
    Ok(bytes.into_iter().map(char::from).collect())
}

fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u8).collect()
}

const HEADER: &str = "ui_mp/menudef.h";
const MAPS: &str = "mp/codmaps.arena";

/// Whether the multiplayer needs a file of United Offensive, by the name the game knows it under.
fn wanted(name: &str) -> bool {
    let Some((top, rest)) = name.split_once('/') else { return false };
    let below = |folders: &[&str]| folders.iter().any(|f| rest.starts_with(f));
    match top {
        // The single player's.
        "video" | "animscripts" | "aitype" | "radiant" => false,
        "maps" | "weapons" => below(&["mp/"]),
        "levelshots" => !below(&["autosave/", "campaign_briefings/"]),
        // The console's menus are made for a controller and for its own lobbies. The ones scripts open are the game's.
        "ui" => below(&["assets/"]),
        "ui_mp" => {
            below(&["assets/", "scriptmenus/"]) && !["callvote.menu", "viewmap.menu"].iter().any(|m| rest.ends_with(m))
        }
        // Made of both.
        "mp" => name != MAPS,
        _ => true,
    }
}

/// The file United Offensive's own version of which counts, of those with the same name.
struct Pick {
    archive: usize,
    index: usize,
}

fn pack(paths: &[PathBuf], f: &Folders, part: &Path, r: &Reporter) -> Result<(), Failure> {
    let mut archives = paths.iter().map(|p| open(p)).collect::<Result<Vec<_>, _>>()?;
    let mut picks: BTreeMap<String, Pick> = BTreeMap::new();
    let mut need = 0;
    for (n, archive) in archives.iter_mut().enumerate() {
        for index in 0..archive.len() {
            let file = archive.by_index_raw(index).map_err(damaged(&paths[n]))?;
            let name = known_as(&file.name().map_err(damaged(&paths[n]))?);
            if !file.is_dir() && (wanted(&name) || name == HEADER || name == MAPS) {
                need += file.compressed_size();
                picks.insert(name, Pick { archive: n, index });
            }
        }
    }
    build::has_room(f, need + (64 << 20))?;

    let mut console = Console::open(f)?;
    let mut both = Vec::new();
    /// What is made of the console's text and United Offensive's.
    type Merge = fn(&str, &str) -> String;
    let merges: [(&str, Merge); 2] = [(HEADER, merge_header), (MAPS, merge_maps)];
    for (name, merge) in merges {
        let Some(pick) = picks.remove(name) else { continue };
        let theirs = text(&mut archives[pick.archive], pick.index).map_err(damaged(&paths[pick.archive]))?;
        both.push((name, console.text(name)?.map_or(theirs.clone(), |ours| merge(&ours, &theirs))));
    }

    let fail = |e: zip::result::ZipError| Failure::io(part, &e.into());
    let mut out = ZipWriter::new(BufWriter::new(File::create(part).map_err(io(part))?));
    for (name, text) in both {
        // No date of its own: the same archives give the same archive.
        out.start_file(name, SimpleFileOptions::DEFAULT.compression_method(CompressionMethod::Deflated))
            .map_err(fail)?;
        out.write_all(&bytes(&text)).map_err(io(part))?;
    }
    let mut done = 0;
    for pick in picks.values() {
        let file = archives[pick.archive].by_index_raw(pick.index).map_err(damaged(&paths[pick.archive]))?;
        done += file.compressed_size();
        out.raw_copy_file(file).map_err(fail)?;
        r.progress(done, need, "bytes");
    }
    let file = out.finish().map_err(fail)?.into_inner().map_err(|e| Failure::io(part, e.error()))?;
    file.sync_all().map_err(io(part))
}

/// `#define NAME value` in a menu header, in order.
fn defines(header: &str) -> impl Iterator<Item = (&str, &str)> {
    header.lines().filter_map(|l| {
        let rest = l.trim_start().strip_prefix("#define")?.trim();
        let (name, value) = rest.split_once(|c: char| c.is_whitespace()).unwrap_or((rest, ""));
        Some((name, value.split("//").next().unwrap_or_default().trim()))
    })
}

/// The console's menu header with what only United Offensive's has. A number of the picture's own parts (`CG_`) that
/// the console gave to another part moves up by a hundred.
fn merge_header(console: &str, theirs: &str) -> String {
    let ours: BTreeMap<_, _> = defines(console).collect();
    let mut more = String::from("\r\n// United Offensive's\r\n");
    for (name, value) in defines(theirs).filter(|(n, _)| !ours.contains_key(n)) {
        let taken = name.starts_with("CG_") && ours.iter().any(|(n, v)| n.starts_with("CG_") && *v == value);
        match value.parse::<u32>().ok().filter(|_| taken) {
            Some(n) => more += &format!("#define {name} {}\r\n", n + 100),
            None => more += &format!("#define {name} {value}\r\n"),
        }
    }
    // Inside the guard, if the header has one.
    match console.trim_end().strip_suffix("#endif") {
        Some(body) if console.trim_start().starts_with("#ifndef") => format!("{body}{more}#endif\r\n"),
        _ => format!("{}\r\n{more}", console.trim_end()),
    }
}

/// The list of maps: the console's, then those only United Offensive has. The console's game type of its own (`hqt`) has
/// no script that goes with United Offensive's.
fn merge_maps(console: &str, theirs: &str) -> String {
    fn blocks(text: &str) -> impl Iterator<Item = &str> {
        text.split('{').skip(1).map(|b| b.split('}').next().unwrap_or_default())
    }
    fn map(block: &str) -> Option<String> {
        let mut words = block.split_whitespace().skip_while(|w| *w != "map").skip(1);
        words.next().map(|w| w.trim_matches('"').to_ascii_lowercase())
    }
    let ours: Vec<_> = blocks(console).filter_map(map).collect();
    let new = blocks(theirs).filter(|b| map(b).is_some_and(|m| !ours.contains(&m)));
    let all = blocks(console).chain(new).map(|b| {
        let b = b.replace(" hqt\"", "\"").replace(" hqt ", " ");
        format!("{{{b}}}\r\n\r\n")
    });
    all.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_official_archives() {
        for name in ["pakuo00.pk3", "pakuo06.pk3"] {
            assert!(is_numbered(name) && !is_localized(name));
        }
        for name in ["pakuo06_lowres.pk3", "nevado.pk3", "zzzzz_cracked.pk3", "pakuo.pk3", "pakuo0a.pk3", "pak0.pk3"] {
            assert!(!is_numbered(name) && !is_localized(name), "{name}");
        }
        assert!(is_localized("localized_spanish_pakuo00.pk3") && !is_localized("localized_english_pak0.pk3"));
    }

    #[test]
    fn what_the_multiplayer_needs() {
        for name in ["maps/mp/mp_foy.bsp", "weapons/mp/bar_mp", "ui_mp/scriptmenus/quickvehicles.menu", "sound/a.wav"] {
            assert!(wanted(name), "{name}");
        }
        for name in [
            "maps/bastogne1.bsp",
            "weapons/sp/bar",
            "video/intro.roq",
            "default_mp.cfg",
            "ui_mp/main.menu",
            "ui_mp/scriptmenus/callvote.menu",
            HEADER,
            MAPS,
        ] {
            assert!(!wanted(name), "{name}");
        }
    }

    #[test]
    fn headers_together() {
        let ours = "#ifndef M\n#define CG_BAR 89 // bar\n#define FEEDER 0x10\n#define SIZE 1 2\n#endif\n";
        let theirs = "#define CG_BAR 90\n#define CG_TANKS 89\n#define CG_JEEP 100\n#define SIZE 3 4\n#define NEW 5 6\n";
        let both = merge_header(ours, theirs);
        let all: Vec<_> = defines(&both).collect();
        let want = [("CG_BAR", "89"), ("FEEDER", "0x10"), ("SIZE", "1 2"), ("CG_TANKS", "189"), ("CG_JEEP", "100")];
        assert_eq!(all, [&want[..], &[("NEW", "5 6")]].concat());
        assert!(both.trim_end().ends_with("#endif"));
    }

    #[test]
    fn maps_together() {
        let ours = "{\n map \"mp_dawnville\"\n gametype \"dm tdm hq hqt\"\n}\n";
        let theirs = "{\n map \"mp_dawnville\"\n gametype \"dm\"\n}\n{\n map \"mp_foy\"\n gametype \"ctf dm\"\n}\n";
        let both = merge_maps(ours, theirs);
        assert_eq!((both.matches('{').count(), both.matches("mp_dawnville").count()), (2, 1));
        assert!(both.contains("\"dm tdm hq\"") && both.contains("\"ctf dm\"") && !both.contains("hqt"));
    }
}
