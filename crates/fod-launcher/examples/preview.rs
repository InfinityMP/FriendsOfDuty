//! Writes a picture of each of the launcher's pages to a folder, without a window or a graphics card.

#[path = "../src/browse.rs"]
#[allow(dead_code)]
mod browse;
#[path = "../src/config.rs"]
#[allow(dead_code)]
mod config;
#[path = "../src/find.rs"]
#[allow(dead_code)]
mod find;
#[path = "../src/packed.rs"]
mod packed;
#[path = "../src/pages.rs"]
mod pages;
#[path = "../src/paint.rs"]
#[allow(dead_code)]
mod paint;

use browse::{Browse, Row, Side};
use config::Sources;
use pages::{Offer, Page, Slot, View, What};
use paint::Picture;
use std::path::Path;

fn write(path: &Path, pixels: &[u8], width: u32, height: u32) -> Result<(), Box<dyn std::error::Error>> {
    let mut e = png::Encoder::new(std::fs::File::create(path)?, width, height);
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(pixels)?;
    Ok(())
}

/// A page with nothing going on, which each picture then changes what it needs.
fn plain<'a>(page: Page, sources: &'a Sources) -> View<'a> {
    View {
        page,
        sources,
        game: None,
        doing: "",
        overall: 0.0,
        log: &[],
        trouble: None,
        pointer: None,
        chosen: 9,
        browse: None,
        pad: false,
        offer: None,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("which folder?")?;
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder)?;
    let (width, height) = (1280usize, 720usize);
    let art = Picture::read(packed::BACKGROUND).ok();
    let logo = Picture::read(packed::LOGO).ok();
    let behind = pages::backdrop(art.as_ref(), logo.as_ref(), width, height);

    let nothing = Sources::default();
    let whole = Sources {
        pkg: Some("/home/deck/Games/Call Of Duty US.pkg".into()),
        raps: vec!["/home/deck/Games/UP0002-NPUB30065_00.rap".into()],
        keys: Some("/home/deck/Games/ps3.keys".into()),
    };
    let log: Vec<String> = [
        "1 of 6: Checking your files (837 of 940 MB)",
        "2 of 6: Unpacking the game's files (627 of 920 MB)",
        "3 of 6: Opening the game's programs",
        "4 of 6: Reading the game's code",
        "5 of 6: Building the game for this computer (6,784 of 11,703 functions)",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    let game = Path::new("/home/deck/Games/FriendsOfDuty/Game");

    // A folder of the kind somebody would look through on a Deck, without putting one on the disk to picture it.
    let at = Path::new("/run/media/deck/SD CARD/PS3 games");
    let mut looking = Browse::new(Slot::Pkg, Some(&std::env::current_dir()?));
    looking.at = at.to_path_buf();
    looking.side = Side::List;
    looking.chosen = 3;
    let made = |name: &str, folder: bool, size: Option<u64>| Row {
        path: at.join(name),
        name: name.to_string(),
        folder,
        fits: !folder && name.to_ascii_lowercase().ends_with(".pkg"),
        size,
    };
    looking.rows = vec![
        made("backups", true, None),
        made("exdata", true, None),
        made("Burnout Paradise.pkg", false, Some(2_040_109_465)),
        made("Call Of Duty US.pkg", false, Some(986_982_809)),
        made("Mirrors Edge.pkg", false, Some(4_301_209_088)),
        made("Tekken 6.pkg", false, Some(3_190_109_465)),
    ];

    let offer = || Offer {
        title: "A NEWER ONE IS OUT",
        detail: "V0.2.0",
        act: Some(("UPDATE", What::Update)),
        bar: None,
        danger: false,
    };

    let pages: [(&str, View); 7] = [
        ("1-nothing.png", plain(Page::Files, &nothing)),
        ("2-files.png", View { pointer: Some([1120.0, 572.0]), ..plain(Page::Files, &whole) }),
        (
            "3-looking.png",
            View { chosen: usize::MAX, browse: Some(&looking), pad: true, ..plain(Page::Browse, &nothing) },
        ),
        (
            "4-working.png",
            View {
                game: Some(game),
                doing: "Building the game for this computer (6,784 of 11,703 functions)",
                overall: 0.823,
                log: &log,
                ..plain(Page::Working, &whole)
            },
        ),
        (
            "5-trouble.png",
            View {
                game: Some(game),
                doing: "Checking your files",
                overall: 0.12,
                log: &log[..1],
                trouble: Some("the keys do not open this package (badkeys)"),
                ..plain(Page::Working, &whole)
            },
        ),
        (
            "6-ready.png",
            View { game: Some(game), overall: 1.0, pointer: Some([180.0, 460.0]), ..plain(Page::Ready, &whole) },
        ),
        ("7-newer.png", View { game: Some(game), overall: 1.0, offer: Some(offer()), ..plain(Page::Ready, &whole) }),
    ];
    for (name, view) in pages {
        let picture = pages::draw(&view).picture(width, height, Some(&behind));
        write(&folder.join(name), &picture, width as u32, height as u32)?;
        println!("{name}");
    }
    Ok(())
}
