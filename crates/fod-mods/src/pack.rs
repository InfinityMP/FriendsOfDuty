//! The files of a mod as an archive the game can read: it looks in archives before it looks in folders.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Every file below `folder`, by the name the game gives it.
fn files(folder: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let (mut out, mut todo) = (Vec::new(), vec![(String::new(), folder.to_path_buf())]);
    while let Some((below, folder)) = todo.pop() {
        for e in std::fs::read_dir(folder)? {
            let e = e?;
            let name = format!("{below}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                todo.push((format!("{name}/"), e.path()));
            } else {
                out.push((name, e.path()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// What the files are like, to notice when one changes.
fn state(files: &[(String, PathBuf)]) -> std::io::Result<String> {
    let mut out = String::from("1\n");
    for (name, path) in files {
        let m = path.metadata()?;
        let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
        out += &format!("{name} {} {time}\n", m.len());
    }
    Ok(out)
}

/// Makes the archive at `to` from the files in `folder`, unless it is there already and nothing has changed.
pub fn pack(folder: &Path, to: &Path) -> std::io::Result<()> {
    let files = files(folder)?;
    let state = state(&files)?;
    let note = to.with_extension("txt");
    if to.is_file() && std::fs::read_to_string(&note).is_ok_and(|n| n == state) {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&note);
    let part = to.with_extension("part");
    let mut out = ZipWriter::new(BufWriter::new(File::create(&part)?));
    for (name, path) in &files {
        out.start_file(name, SimpleFileOptions::DEFAULT.compression_method(CompressionMethod::Stored))?;
        std::io::copy(&mut File::open(path)?, &mut out)?;
    }
    out.finish()?.flush()?;
    std::fs::rename(&part, to)?;
    std::fs::write(&note, state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn made_again_only_when_something_changed() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("files"), folder.path().join("cache").join("a.pk3"));
        std::fs::create_dir_all(from.join("maps/mp")).unwrap();
        std::fs::write(from.join("maps/mp/x.gsc"), "main()").unwrap();
        std::fs::write(from.join("a.cfg"), "a").unwrap();
        pack(&from, &to).unwrap();
        let read = |name: &str| {
            let mut z = zip::ZipArchive::new(File::open(&to).unwrap()).unwrap();
            let mut s = String::new();
            z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
            (z.len(), s)
        };
        assert_eq!(read("maps/mp/x.gsc"), (2, "main()".into()));
        let time = || to.metadata().unwrap().modified().unwrap();
        let before = time();
        pack(&from, &to).unwrap();
        assert_eq!(time(), before);
        std::fs::write(from.join("a.cfg"), "longer").unwrap();
        pack(&from, &to).unwrap();
        assert_eq!(read("a.cfg"), (2, "longer".into()));
    }
}
