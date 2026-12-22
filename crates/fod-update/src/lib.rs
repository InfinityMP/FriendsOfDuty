//! Keeping Friends of Duty up to date: what is released, what we have, and the note the updater is handed.
//!
//! The launcher does the asking and the fetching, because it has a window to show it in. The updater only moves
//! files that are already on the disk and already checked, so the one program that can break an installation never
//! touches the network.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where releases are published. It can be pointed elsewhere for a trial run.
pub fn repository() -> String {
    std::env::var("FOD_UPDATE_REPO").unwrap_or_else(|_| "anarqz/FriendsOfDuty".to_string())
}

/// What we call ourselves when asking. It names the program and nothing about whoever is running it.
const AGENT: &str = concat!("friends-of-duty-launcher/", env!("CARGO_PKG_VERSION"));

/// How long an answer is kept before asking again. GitHub allows sixty questions an hour from one address, and a
/// houseful of Steam Decks shares one.
const KEEP: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

// ------------------------------------------------------------------ versions

/// A released version: three numbers, as in `v0.2.1`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Serialize, Deserialize)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Reads `0.2.1` or `v0.2.1`. Anything after the three numbers, such as `-rc1`, makes it no version at all,
    /// so a trial release is never taken for a finished one.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim().strip_prefix('v').unwrap_or(text.trim());
        let mut parts = text.split('.');
        let mut next = || parts.next()?.parse::<u32>().ok();
        let (a, b, c) = (next()?, next()?, next()?);
        parts.next().is_none().then_some(Self(a, b, c))
    }

    /// The one this program was built as.
    pub fn ours() -> Self {
        Self::read(env!("CARGO_PKG_VERSION")).unwrap_or_default()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

// ------------------------------------------------------------------ what is released

/// One file of a release.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    /// The hash GitHub itself records. A file without one is never installed.
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: u64,
}

/// A release, as far as we care about it.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    #[serde(default)]
    pub notes: String,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }

    /// Whether every file this machine needs is in it, with a hash.
    pub fn whole(&self) -> bool {
        wanted().iter().all(|n| self.asset(n).is_some_and(|a| a.sha256.is_some()))
    }
}

/// The files this build replaces when it updates itself.
pub fn wanted() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["fod-launcher.exe", "fod-updater.exe", "fod-exporter.exe", "fod-game.exe"]
    }
    #[cfg(not(windows))]
    {
        if in_appimage() {
            &["FriendsOfDuty-x86_64.AppImage"]
        } else {
            &["fod-launcher", "fod-updater", "fod-exporter", "fod-game"]
        }
    }
}

/// Whether this is the one-file Linux build, which is replaced whole.
pub fn in_appimage() -> bool {
    std::env::var_os("APPIMAGE").is_some()
}

// ------------------------------------------------------------------ asking

/// Asks what the newest release is. `None` means there is nothing newer than what we have.
pub fn newer_than(ours: Version, keep_in: Option<&Path>) -> Result<Option<Release>, String> {
    let release = latest(keep_in)?;
    Ok((release.version > ours).then_some(release))
}

/// The newest finished release, from an answer kept earlier if it is still fresh.
pub fn latest(keep_in: Option<&Path>) -> Result<Release, String> {
    let kept = keep_in.map(|f| f.join("latest.json"));
    if let Some(path) = &kept
        && let Ok(when) = std::fs::metadata(path).and_then(|m| m.modified())
        && when.elapsed().is_ok_and(|since| since < KEEP)
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(release) = serde_json::from_str::<Release>(&text)
    {
        return Ok(release);
    }
    let release = ask()?;
    if let Some(path) = &kept
        && let Ok(text) = serde_json::to_string(&release)
    {
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(path, text);
    }
    Ok(release)
}

/// Asks GitHub, and if it will not answer, reads the release's own page instead.
fn ask() -> Result<Release, String> {
    let repo = repository();
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    match get(&url, &["-H", "Accept: application/vnd.github+json"]) {
        Ok((200, body)) => from_api(&body),
        // Sixty questions an hour are allowed from one address, and a house of Steam Decks shares one.
        Ok((403 | 429, _)) => from_page(&repo),
        Ok((404, _)) => Err("there are no releases yet".into()),
        Ok((code, _)) => Err(format!("GitHub answered {code}")),
        Err(e) => Err(e),
    }
}

/// Reads the answer GitHub's own interface gives.
fn from_api(body: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Err("the newest release is not finished".into());
    }
    let tag = v["tag_name"].as_str().ok_or("that release has no tag")?.to_string();
    let version = Version::read(&tag).ok_or_else(|| format!("{tag} is not a version we understand"))?;
    let assets = v["assets"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some(Asset {
                        name: a["name"].as_str()?.to_string(),
                        url: a["browser_download_url"].as_str()?.to_string(),
                        sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string),
                        size: a["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release { tag, version, notes: v["body"].as_str().unwrap_or_default().to_string(), assets })
}

/// Reads the list of files from the release's own page, which says the same hashes and is not rationed.
fn from_page(repo: &str) -> Result<Release, String> {
    // Where "latest" leads tells us the tag without asking the interface.
    let (_, head) = get(&format!("https://github.com/{repo}/releases/latest"), &["-I"])?;
    let tag = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().starts_with("location:").then(|| l.rsplit('/').next()))
        .flatten()
        .map(|t| t.trim().to_string())
        .ok_or("GitHub would not say which release is the newest")?;
    let version = Version::read(&tag).ok_or_else(|| format!("{tag} is not a version we understand"))?;
    let (code, page) = get(&format!("https://github.com/{repo}/releases/expanded_assets/{tag}"), &[])?;
    if code != 200 {
        return Err(format!("the release's own page answered {code}"));
    }
    let mut assets = Vec::new();
    // Each file is a link, and its hash is written beside it as "sha256:...".
    for piece in page.split("href=\"").skip(1) {
        let Some(href) = piece.split('"').next() else { continue };
        if !href.contains("/releases/download/") {
            continue;
        }
        let Some(name) = href.rsplit('/').next().map(str::to_string) else { continue };
        let rest = piece.split("href=\"").next().unwrap_or("");
        let sha256 = rest
            .split("sha256:")
            .nth(1)
            .map(|t| t.chars().take_while(char::is_ascii_hexdigit).collect::<String>())
            .filter(|h| h.len() == 64);
        assets.push(Asset { name, url: format!("https://github.com{href}"), sha256, size: 0 });
    }
    Ok(Release { tag, version, notes: String::new(), assets })
}

/// Fetches something, giving what the server said and what it sent.
fn get(url: &str, more: &[&str]) -> Result<(u16, String), String> {
    let out = std::process::Command::new(curl())
        .args(["-sS", "-L", "--proto", "=https", "--tlsv1.2", "--max-time", "30", "-A", AGENT])
        .args(more)
        .args(["-w", "\n%{http_code}", url])
        .output()
        .map_err(|e| format!("this system cannot reach the network: {e}"))?;
    if !out.status.success() {
        return Err(format!("could not ask GitHub: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let said = String::from_utf8_lossy(&out.stdout);
    let (body, code) = said.rsplit_once('\n').ok_or("the answer made no sense")?;
    Ok((code.trim().parse().unwrap_or(0), body.to_string()))
}

/// Fetches a file and makes sure it is the one that was promised.
pub fn fetch(asset: &Asset, to: &Path) -> Result<(), String> {
    let expect =
        asset.sha256.as_deref().ok_or_else(|| format!("{} has no hash, so it is not installed", asset.name))?;
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let part = to.with_extension("part");
    let out = std::process::Command::new(curl())
        .args(["-sS", "-L", "--proto", "=https", "--tlsv1.2", "-A", AGENT, "-o"])
        .arg(&part)
        .args(["--", &asset.url])
        .output()
        .map_err(|e| format!("this system cannot reach the network: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{} would not come down: {}", asset.name, String::from_utf8_lossy(&out.stderr).trim()));
    }
    let got = hash(&part)?;
    if !got.eq_ignore_ascii_case(expect) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{} is not the file that was promised", asset.name));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// The hash of a file, as sixty-four letters.
pub fn hash(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut sum = Sha256::new();
    std::io::copy(&mut file, &mut sum).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn curl() -> &'static str {
    "curl"
}

// ------------------------------------------------------------------ where we live

/// The program being updated: the one file on Linux, else the folder the programs sit in.
pub fn ours() -> Result<PathBuf, String> {
    if let Some(one) = std::env::var_os("APPIMAGE") {
        return Ok(PathBuf::from(one));
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    me.parent().map(Path::to_path_buf).ok_or_else(|| "the launcher is nowhere".into())
}

/// Why this copy cannot replace itself, if it cannot. Somewhere the system owns is left well alone.
pub fn why_not() -> Option<String> {
    let place = match ours() {
        Ok(p) => p,
        Err(e) => return Some(e),
    };
    let folder = if place.is_dir() { place.clone() } else { place.parent()?.to_path_buf() };
    for owned in ["/usr", "/opt", "/nix", "/app"] {
        if folder.starts_with(owned) {
            return Some(format!("it was installed in {owned}, which the system looks after"));
        }
    }
    if std::env::var_os("container").is_some() || std::env::var_os("FLATPAK_ID").is_some() {
        return Some("it is packaged, so its own packager updates it".into());
    }
    // The Infinity Launcher and Recomp Launcher install a release they chose, put their manifest beside it, and say so
    // to what they start: an update of our own would fight theirs.
    if std::env::var("RECOMPLAUNCHER").as_deref() == Ok("1") || folder.join("recomplauncher.json").is_file() {
        return Some("the launcher it was installed with updates it".into());
    }
    let test = folder.join(".fod-can-write");
    match std::fs::write(&test, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&test);
            None
        }
        Err(e) => Some(format!("{} cannot be written to: {e}", folder.display())),
    }
}

/// Where downloads and notes are kept while an update is going on.
pub fn workshop() -> Option<PathBuf> {
    let folder = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        PathBuf::from(x)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".local").join("share")
    };
    Some(folder.join("friends-of-duty").join("updates"))
}

// ------------------------------------------------------------------ the note the updater is handed

/// One file to put in place.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// What the launcher asks the updater to do. Everything in it is already on the disk and already checked.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Job {
    #[serde(default = "one")]
    pub v: u32,
    /// The launcher, which must be gone before anything is moved.
    pub pid: u32,
    /// Nothing may be put outside this.
    pub root: PathBuf,
    pub files: Vec<Move>,
    /// What to start again afterwards, and with what.
    pub relaunch: Option<PathBuf>,
    #[serde(default)]
    pub arguments: Vec<String>,
    pub from: String,
    pub to: String,
}

const fn one() -> u32 {
    1
}

/// How it went, left for the launcher to find when it starts again.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Result_ {
    pub ok: bool,
    pub to: String,
    pub text: String,
}

impl Job {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let job: Self = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if job.v != 1 {
            return Err(format!("this note was written for a newer updater (v{})", job.v));
        }
        job.sound()?;
        Ok(job)
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Refuses the whole note if any file would land outside the folder it names, however the path is written.
    pub fn sound(&self) -> Result<(), String> {
        if self.files.is_empty() {
            return Err("there is nothing to put in place".into());
        }
        let root = self.root.canonicalize().unwrap_or_else(|_| self.root.clone());
        for m in &self.files {
            let to = m.to.parent().map_or_else(|| m.to.clone(), |f| f.canonicalize().unwrap_or_else(|_| f.into()));
            if !to.starts_with(&root) {
                return Err(format!("{} is outside {}", m.to.display(), root.display()));
            }
            if m.to.file_name().is_none() {
                return Err(format!("{} is not a file", m.to.display()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_read_and_compare() {
        assert_eq!(Version::read("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::read("0.1.0"), Some(Version(0, 1, 0)));
        assert_eq!(Version::read("1.2"), None);
        assert_eq!(Version::read("1.2.3.4"), None);
        assert_eq!(Version::read("v0.2.0-rc1"), None, "a trial release is not a finished one");
        assert!(Version(0, 2, 0) > Version(0, 1, 9));
        assert!(Version(1, 0, 0) > Version(0, 99, 99));
        assert_eq!(Version(0, 1, 0).to_string(), "0.1.0");
    }

    #[test]
    fn an_answer_from_github_is_understood() {
        let body = r#"{"tag_name":"v0.2.0","draft":false,"prerelease":false,"body":"notes here","assets":[
            {"name":"fod-launcher.exe","browser_download_url":"https://e/x","digest":"sha256:ab12","size":44},
            {"name":"nohash","browser_download_url":"https://e/y","size":1}]}"#;
        let r = from_api(body).expect("read");
        assert_eq!((r.tag.as_str(), r.version), ("v0.2.0", Version(0, 2, 0)));
        assert_eq!(r.notes, "notes here");
        assert_eq!(r.asset("fod-launcher.exe").and_then(|a| a.sha256.clone()), Some("ab12".into()));
        assert_eq!(r.asset("nohash").and_then(|a| a.sha256.clone()), None, "no hash is kept as none");
    }

    #[test]
    fn a_release_that_is_not_finished_is_not_offered() {
        let draft = r#"{"tag_name":"v9.9.9","draft":true,"assets":[]}"#;
        assert!(from_api(draft).is_err());
        let early = r#"{"tag_name":"v9.9.9","draft":false,"prerelease":true,"assets":[]}"#;
        assert!(from_api(early).is_err());
    }

    #[test]
    fn a_release_is_whole_only_when_every_file_has_a_hash() {
        let with = |names: &[&str], hashed: bool| Release {
            tag: "v1.0.0".into(),
            version: Version(1, 0, 0),
            notes: String::new(),
            assets: names
                .iter()
                .map(|n| Asset {
                    name: (*n).to_string(),
                    url: "https://e".into(),
                    sha256: hashed.then(|| "a".repeat(64)),
                    size: 1,
                })
                .collect(),
        };
        assert!(with(wanted(), true).whole());
        assert!(!with(wanted(), false).whole(), "without hashes it is not installed");
        assert!(!with(&[], true).whole());
    }

    #[test]
    fn a_note_that_would_write_outside_its_folder_is_refused() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path().to_path_buf();
        let good = Job {
            v: 1,
            pid: 1,
            root: root.clone(),
            files: vec![Move { from: root.join("new"), to: root.join("fod-launcher") }],
            relaunch: None,
            arguments: Vec::new(),
            from: "0.1.0".into(),
            to: "0.2.0".into(),
        };
        assert!(good.sound().is_ok());
        let out =
            Job { files: vec![Move { from: root.join("new"), to: root.join("..").join("elsewhere") }], ..good.clone() };
        assert!(out.sound().is_err(), "climbing out of the folder is refused");
        let empty = Job { files: Vec::new(), ..good.clone() };
        assert!(empty.sound().is_err());
    }

    #[test]
    fn a_note_is_written_and_read_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path().to_path_buf();
        let job = Job {
            v: 1,
            pid: 42,
            root: root.clone(),
            files: vec![Move { from: root.join("staged"), to: root.join("fod-launcher") }],
            relaunch: Some(root.join("fod-launcher")),
            arguments: vec!["--play".into()],
            from: "0.1.0".into(),
            to: "0.2.0".into(),
        };
        let path = root.join("job.json");
        job.write(&path).expect("written");
        let back = Job::read(&path).expect("read");
        assert_eq!((back.pid, back.files.len(), back.arguments.len()), (42, 1, 1));
        assert_eq!(back.to, "0.2.0");
    }

    #[test]
    fn a_note_from_a_newer_updater_is_refused_rather_than_guessed_at() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("job.json");
        std::fs::write(&path, r#"{"v":99,"pid":1,"root":"/","files":[],"from":"0","to":"1"}"#).expect("written");
        let said = Job::read(&path).expect_err("refused");
        assert!(said.contains("newer"), "{said}");
    }

    #[test]
    fn a_file_is_hashed_the_way_the_world_hashes_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("a");
        std::fs::write(&path, b"abc").expect("written");
        // The hash of "abc", which every implementation agrees on.
        assert_eq!(hash(&path).expect("hashed"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn the_files_we_replace_are_named_for_this_build() {
        let names = wanted();
        assert!(!names.is_empty());
        assert!(names.iter().any(|n| n.contains("launcher")), "{names:?}");
        if cfg!(windows) {
            assert!(names.iter().all(|n| n.ends_with(".exe")), "{names:?}");
        }
    }
}
