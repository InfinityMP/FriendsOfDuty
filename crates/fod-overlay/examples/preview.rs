//! Writes pictures of every page and of all buttons to a folder, without the game.

use fod_overlay::buttons::{Button::*, Look, button};
use fod_overlay::figures::{Facts, Figures, Line};
use fod_overlay::shape::{IRON, Shape, picture};
use fod_overlay::{Ask, Input, Overlay, Settings, Style};
use std::path::Path;
use std::time::{Duration, Instant};

fn write(path: &Path, shapes: &[Shape], width: usize, height: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut e = png::Encoder::new(std::fs::File::create(path)?, width as u32, height as u32);
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(&picture(shapes, width, height))?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("which folder?")?;
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder)?;
    let looks = [Look::Keyboard, Look::Xbox, Look::PlayStation, Look::Nintendo];
    let styles = [Style::Keyboard, Style::Xbox, Style::PlayStation, Style::Nintendo, Style::Automatic];
    for (page, style) in styles.into_iter().enumerate() {
        let mut o = Overlay::new(Settings { buttons: style, ..Settings::default() });
        o.give(Input::Toggle);
        for _ in 0..page {
            o.give(Input::Next);
        }
        write(&folder.join(format!("page{page}.png")), &o.draw(1280.0, 720.0), 1280, 720)?;
    }
    let long = "The connection to the host was lost & the match is over.\n\n".to_string() + &"More words. ".repeat(36);
    let messages = [("Please reconnect the controller.", Ask::Nothing), (&long, Ask::Fine), ("Leave?", Ask::YesOrNo)];
    for (n, (text, ask)) in messages.into_iter().enumerate() {
        let mut o = Overlay::new(Settings::default());
        o.tell(Some((text.into(), ask)), Instant::now() - Duration::from_secs(1));
        write(&folder.join(format!("message{n}.png")), &o.draw(1280.0, 720.0), 1280, 720)?;
    }
    for (figures, name) in [(Figures::Rate, "figures1.png"), (Figures::All, "figures2.png")] {
        let mut o = Overlay::new(Settings { figures, ..Settings::default() });
        let times = (0..200).map(|n| if n % 37 == 0 { 16.7 } else { 8.3 + (n % 5) as f32 * 0.1 }).collect();
        let line = |name, values: &[&str]| Line::new(name, values.iter().map(|v| v.to_string()));
        o.facts = Facts {
            rate: 119.7,
            low: Some((104.0, 71.0)),
            apart: 8.4,
            longest: 16.7,
            late: 3,
            due: 8.3,
            times,
            groups: vec![
                vec![
                    line("GPU", &["45 %", "62 C", "48 W"]),
                    line("VRAM", &["1.2 GB", "OF 8.0", "1980 MHZ"]),
                    line("CPU", &["100 %", "", "GAME 100 %"]),
                ],
                vec![line("GAME LOGIC", &["2.1 MS"]), line("NEW SHADERS, TEXTURES", &["0", "3"])],
                vec![line("SCREEN", &["120 HZ", "1 EACH"]), line("DRAWN AT", &["1920 X 1080, 4X"])],
            ],
            names: vec!["A graphics card".into(), "A processor with 16 cores".into()],
        };
        write(&folder.join(name), &o.draw(1280.0, 720.0), 1280, 720)?;
    }
    let all = [Cross, Circle, Square, Triangle, L1, R1, L2, R2, L3, R3, Start, Select, Pad, Up, Down, Left, Right];
    let mut shapes = vec![Shape::round([-2.0, -2.0, 1300.0, 400.0], 0.0, IRON)];
    for (y, (look, menu)) in looks.into_iter().map(|l| (l, true)).chain([(Look::Keyboard, false)]).enumerate() {
        for (x, b) in all.into_iter().enumerate() {
            let at = [8.0 + x as f32 * 74.0, 8.0 + y as f32 * 74.0];
            shapes.extend(button(b, look, menu).into_iter().map(|s| s.placed(64.0, at)));
        }
    }
    write(&folder.join("buttons.png"), &shapes, 1270, 380)
}
