//! The game's archives and the mods', read before the game itself runs, in the order in which the game looks.

use fod_runtime::machine::Pack;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// What the game puts an archive's name in order by: of two files with one name, that in the later archive counts.
fn order(name: &str) -> (u8, String) {
    let name = name.to_ascii_lowercase();
    let rank = match &name {
        n if n.starts_with("localized_") => 0,
        n if n.contains("_ps3") => 2,
        _ => 1,
    };
    (rank, name)
}

#[derive(Default)]
pub struct Archives {
    /// The last one counts.
    packs: Vec<Pack>,
    /// Opened when somebody first asks: which archive each file is in, and its number there.
    open: Option<Open>,
}

struct Open {
    archives: Vec<ZipArchive<BufReader<File>>>,
    files: HashMap<String, (usize, usize)>,
}

impl Archives {
    /// Those in the game's own folder, and `more`, which take the place of any with the same name.
    pub fn new(main: &Path, more: &[Pack]) -> Self {
        let own = std::fs::read_dir(main)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| Pack { name: e.file_name().to_string_lossy().into_owned(), path: e.path() });
        let mut packs: Vec<Pack> = own
            .filter(|p| p.name.to_ascii_lowercase().ends_with(".pk3"))
            .filter(|p| more.iter().all(|m| !m.name.eq_ignore_ascii_case(&p.name)))
            .chain(more.iter().cloned())
            .collect();
        packs.sort_by_key(|p| order(&p.name));
        Self { packs, open: None }
    }

    /// `path` is in small letters.
    pub fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        let open = self.open.get_or_insert_with(|| open(&self.packs));
        let &(archive, n) = open.files.get(path)?;
        let mut file = open.archives[archive].by_index(n).ok()?;
        let mut out = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut out).ok()?;
        Some(out)
    }
}

fn open(packs: &[Pack]) -> Open {
    let (mut archives, mut files) = (Vec::new(), HashMap::new());
    for p in packs {
        let read = File::open(&p.path).map_err(|e| e.to_string());
        match read.and_then(|f| ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())) {
            Ok(mut a) => {
                for n in 0..a.len() {
                    if let Some(name) =
                        a.by_index_raw(n).ok().and_then(|f| f.name().ok().map(|n| n.to_ascii_lowercase()))
                    {
                        files.insert(name, (archives.len(), n));
                    }
                }
                archives.push(a);
            }
            Err(e) => fod_runtime::report::log(&format!("{}: {e}", p.path.display())),
        }
    }
    Open { archives, files }
}

/// Makes an archive of these files at `to`, unless it is there already.
pub fn write<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>, to: &Path) -> std::io::Result<()> {
    let mut out = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // Without a time in it, so that the same files always make the same archive.
    let plain = SimpleFileOptions::DEFAULT.compression_method(CompressionMethod::Stored);
    for (name, data) in files {
        out.start_file(name, plain)?;
        out.write_all(data)?;
    }
    let made = out.finish()?.into_inner();
    if std::fs::read(to).is_ok_and(|there| there == made) {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = to.with_extension("part");
    std::fs::write(&part, made)?;
    std::fs::rename(&part, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_later_archive_counts() {
        let folder = tempfile::tempdir().unwrap();
        let make = |name: &str, files: &[(&str, &str)]| {
            let path = folder.path().join(name);
            write(files.iter().map(|(n, d)| (*n, d.as_bytes())), &path).unwrap();
            path
        };
        make("pak5.pk3", &[("a.txt", "pak5"), ("b.txt", "pak5"), ("Dir/C.txt", "pak5")]);
        make("pak_ps3.pk3", &[("a.txt", "ps3")]);
        make("localized_z_ps3.pk3", &[("a.txt", "localized"), ("d.txt", "localized")]);
        let other = tempfile::tempdir().unwrap();
        let mod_file = other.path().join("x");
        write([("b.txt", &b"mod"[..])].into_iter(), &mod_file).unwrap();
        let more = [Pack { name: "zz20_x_ps3.pk3".into(), path: mod_file }];
        let mut a = Archives::new(folder.path(), &more);
        let mut read = |n: &str| a.read(n).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(read("a.txt").unwrap(), "ps3");
        assert_eq!(read("b.txt").unwrap(), "mod");
        assert_eq!(read("dir/c.txt").unwrap(), "pak5");
        assert_eq!(read("d.txt").unwrap(), "localized");
        assert_eq!(read("e.txt"), None);
    }

    #[test]
    fn written_once() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("a").join("files.pk3");
        let make = |text: &'static str| write([("a", text.as_bytes())].into_iter(), &to).unwrap();
        make("one");
        let before = std::fs::read(&to).unwrap();
        make("one");
        assert_eq!(std::fs::read(&to).unwrap(), before);
        make("two");
        assert_ne!(std::fs::read(&to).unwrap(), before);
    }
}
