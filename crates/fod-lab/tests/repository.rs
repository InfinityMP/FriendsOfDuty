//! Nothing of the game, and no key, licence or token, may be in the repository.

use std::path::Path;
use std::process::Command;

/// Long hexadecimal texts that are no secret.
const KNOWN: [&str; 12] = [
    // SHA-256 of the archives of United Offensive's last official version, by which the exporter knows them.
    "55c99e2c77e12e2fff10d4df09596d14340fddc0f88e0e61a4375f298ea77731",
    "d7a8684d05019c7d1614a5b439808879bcdc456de8fb439443f1e2124a6dcac3",
    "2d72e35df8f9f999dffe715a1a78b3345710bd82c4d2d903a1f7a3ff3a482b84",
    "d16dc9a29ede6d6f887c0fcad3d0b7c5974ae2afc2de0cb87789e77e7f193104",
    "f9e85eefc13c30e6edba9c63820dda013c212b7e83e9429237db02b529a4af06",
    "0404829033a01aa9914b5b95a9029fa67e85e73c10422eb27ae37f753f2e4a9c",
    "3d03816e18c460cfd4d4a9c70d04fa959f69953d4afd57317332e289255b71c2",
    "38fa7e0813fb3d82c51a2809ac85ec059ef0673478a31bd237d466521bc200b0",
    // SHA-256 of the two packages.
    "a478a73904a9fcf3a5009d00235b72c9bec0108335cb2e0d649c712ffa51e532",
    "3721dc01a901e0c6580ce4202990c6569d8f81683c212aeb4218470f4b1e176f",
    // Made up, in a test.
    "00112233445566778899AABBCCDDEEFF",
    // The SHA-256 of "abc", which every book on the subject prints, used to check our own hashing.
    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
];

/// What is wrong with a file, if anything.
fn problem(path: &str, bytes: &[u8]) -> Option<String> {
    const ENDINGS: [&str; 15] = [
        "pkg", "rap", "rif", "edat", "keys", "self", "sprx", "prx", "elf", "bin", "pk3", "bsp", "roq", "trp", "fodimg",
    ];
    let ending = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if ENDINGS.contains(&ending.as_str()) {
        return Some("a file type of the game".into());
    }
    let starts: [&[u8]; 6] = [b"\x7fPKG", b"SCE\0", b"\x7fELF", b"NPD\0", b"PK\x03\x04", b"IBSP"];
    if starts.iter().any(|s| bytes.starts_with(s)) {
        return Some("the contents of a game file".into());
    }
    if bytes.len() == 16 || bytes.len() > 1 << 20 {
        return Some(format!("{} bytes: a licence, or too large to be ours", bytes.len()));
    }
    // Our own pictures: the launcher's, and the shots of the launcher shown in the README. These two folders are
    // the only ones that may hold a picture, so a shot of the game itself cannot slip in anywhere else.
    let ours = path.starts_with("crates/fod-launcher/pictures/") || path.starts_with("assets/");
    if ours && ending == "png" && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some("not a text file; add its type here if it is ours".into());
    };
    if path == "Cargo.lock" {
        return None; // checksums of our dependencies
    }
    // The commit a dependency is pinned to, in a manifest.
    let pinned = |w: &str| path.ends_with("Cargo.toml") && w.len() == 40 && text.contains(&format!("rev = \"{w}\""));
    let secret = text.split(|c: char| !c.is_ascii_hexdigit()).find(|w| {
        let made_up = |w: &str| w.as_bytes().chunks(2).all(|p| p == &w.as_bytes()[..2]);
        w.len() >= 32 && !made_up(w) && !KNOWN.contains(w) && !pinned(w)
    });
    // Never print the value itself.
    secret.map(|w| format!("{} hexadecimal digits in a row, which may be a key", w.len()))
}

#[test]
fn nothing_of_the_game_is_committed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Also files that are new and not ignored, so it speaks up before a commit.
    // Through `cmd` on Windows, where git may be a script.
    let mut git = if cfg!(windows) { Command::new("cmd") } else { Command::new("git") };
    if cfg!(windows) {
        git.args(["/C", "git"]);
    }
    let list = git
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(&root)
        .output()
        .expect("git is needed for this test");
    assert!(list.status.success(), "{}", String::from_utf8_lossy(&list.stderr));
    let names = String::from_utf8(list.stdout).unwrap();
    let mut wrong = Vec::new();
    for name in names.split('\0').filter(|n| !n.is_empty()) {
        let Ok(bytes) = std::fs::read(root.join(name)) else { continue }; // deleted, not committed yet
        wrong.extend(problem(name, &bytes).map(|p| format!("{name}: {p}")));
    }
    assert!(names.len() > 100 && wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_check_sees_what_it_should() {
    let key = "0123456789abcdef".repeat(2);
    assert!(problem("a.rap", b"x").is_some());
    assert!(problem("a.txt", &[7; 16]).is_some());
    assert!(problem("a.txt", b"SCE\0 and more than sixteen bytes").is_some());
    assert!(problem("a.rs", format!("let key = \"{key}\"; // text").as_bytes()).is_some());
    assert!(problem("a.rs", b"fn main() { println!(\"hello\"); }").is_none());
    let rev = format!("x = {{ git = \"https://example.org/x\", rev = \"{}\" }}", "0123456789abcdef0123".repeat(2));
    assert!(problem("a/Cargo.toml", rev.as_bytes()).is_none(), "a commit");
    assert!(problem("a/b.rs", rev.as_bytes()).is_some(), "only in a manifest");
    let png = b"\x89PNG\r\n\x1a\n and some more of it";
    assert!(problem("crates/fod-launcher/pictures/logo.png", png).is_none());
    assert!(problem("assets/launcher-ready.png", png).is_none());
    assert!(problem("docs/a-shot-of-the-game.png", png).is_some(), "pictures live in the two folders");
    assert!(problem("crates/fod-launcher/pictures/sneaky.png", b"\x7fPKG and more than sixteen").is_some());
}
