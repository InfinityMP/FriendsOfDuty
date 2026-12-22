//! Friends of Duty's star, as the icon of its programs.
//!
//! On Windows a program's icon is in its own file, where Explorer and the taskbar find it. A program's build script
//! calls [`embed`], which puts the star in at every size Windows asks for, each one scaled from the drawing here rather
//! than by Windows when it is shown. The program's windows show the same icon: [`with_icon`] (feature `window`) gives it
//! them, from the program's own file on Windows and from the drawing elsewhere.

use std::path::Path;

/// The star, as drawn: 256 by 256 pixels, RGBA.
pub const STAR: &[u8] = include_bytes!("../../../assets/icon.png");
/// The sizes a Windows icon is made at: Explorer, the taskbar and the title bar each take the one they need, at any
/// scale of the screen.
pub const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
/// The icon's number among the program's resources. Windows shows a program's lowest icon group as its icon.
pub const GROUP: u16 = 1;

/// A square picture, RGBA, its alpha not multiplied in.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// The star at its own size.
pub fn star() -> Picture {
    let mut reader = png::Decoder::new(std::io::Cursor::new(STAR)).read_info().expect("the star is a PNG");
    let mut rgba = vec![0; reader.output_buffer_size().expect("the star is small")];
    let info = reader.next_frame(&mut rgba).expect("the star is a PNG");
    assert_eq!(
        (info.width, info.height, info.color_type, info.bit_depth),
        (256, 256, png::ColorType::Rgba, png::BitDepth::Eight),
        "the star is drawn 256 by 256, RGBA"
    );
    rgba.truncate(info.buffer_size());
    Picture { size: 256, rgba }
}

/// `p` made smaller: each new pixel is the average of the part of `p` it covers, weighed by how much of each pixel it
/// covers. The colours are weighed by their alpha too, so that a clear pixel's colour does not darken an edge.
pub fn scaled(p: &Picture, size: u32) -> Picture {
    assert!(size > 0 && size <= p.size, "a picture is only made smaller");
    let step = f64::from(p.size) / f64::from(size);
    // What each new pixel along one side covers of the old: (first old pixel, how much of each).
    let spans: Vec<(usize, Vec<f64>)> = (0..size)
        .map(|n| {
            let (from, to) = (f64::from(n) * step, f64::from(n + 1) * step);
            let first = from.floor() as usize;
            let last = (to.ceil() as usize).min(p.size as usize);
            (first, (first..last).map(|i| (to.min(i as f64 + 1.0) - from.max(i as f64)).max(0.0)).collect())
        })
        .collect();
    let width = p.size as usize;
    let mut rgba = Vec::with_capacity(size as usize * size as usize * 4);
    for (y0, ys) in &spans {
        for (x0, xs) in &spans {
            let mut sum = [0f64; 4];
            for (dy, wy) in ys.iter().enumerate() {
                for (dx, wx) in xs.iter().enumerate() {
                    let at = ((y0 + dy) * width + x0 + dx) * 4;
                    let px = &p.rgba[at..at + 4];
                    let a = f64::from(px[3]) * wy * wx;
                    for c in 0..3 {
                        sum[c] += f64::from(px[c]) * a;
                    }
                    sum[3] += a;
                }
            }
            let area = step * step;
            let alpha = sum[3] / area;
            for c in sum.iter().take(3) {
                rgba.push(if sum[3] > 0.0 { (c / sum[3]).round().clamp(0.0, 255.0) as u8 } else { 0 });
            }
            rgba.push(alpha.round().clamp(0.0, 255.0) as u8);
        }
    }
    Picture { size, rgba }
}

/// `p` as a PNG file.
pub fn png(p: &Picture) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, p.size, p.size);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.write_header().and_then(|mut w| w.write_image_data(&p.rgba)).expect("a PNG is written to memory");
    out
}

/// The star at every one of [`SIZES`], as PNG files, which Windows takes in an icon since Vista.
pub fn sizes() -> Vec<(u32, Vec<u8>)> {
    let star = star();
    SIZES.iter().map(|&s| (s, if s == star.size { STAR.to_vec() } else { png(&scaled(&star, s)) })).collect()
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// English (United States), as a resource compiler marks them by default.
const LANGUAGE: u16 = 0x0409;

/// A compiled resource file (`.res`) holding the star as icon group [`GROUP`], one icon of it for each of `sizes`.
/// The MSVC linker takes the file as it is among its inputs.
pub fn resources(sizes: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    // A resource file opens with an empty entry, which says it is one of 32 bits.
    entry(&mut out, 0, 0, 0, &[]);
    let mut group = Vec::new();
    for w in [0u16, 1, sizes.len() as u16] {
        group.extend(w.to_le_bytes());
    }
    for (n, (size, png)) in sizes.iter().enumerate() {
        let id = n as u16 + 1;
        entry(&mut out, RT_ICON, id, 0x1010, png);
        // 256 is written as 0, as it does not fit in the byte.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        group.extend([side, side, 0, 0]);
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((png.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    entry(&mut out, RT_GROUP_ICON, GROUP, 0x1030, &group);
    out
}

/// One resource, named by numbers, and its data, which ends on a multiple of four bytes.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    let empty = kind == 0;
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    out.extend([0xFFFF, kind, 0xFFFF, name].iter().flat_map(|w| w.to_le_bytes()));
    out.extend(0u32.to_le_bytes());
    out.extend(flags.to_le_bytes());
    out.extend(if empty { 0u16 } else { LANGUAGE }.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// For a program's build script: on Windows with the MSVC linker, puts the star in the program as its icon. Elsewhere
/// it does nothing, as a program on Linux has no icon of its own: its desktop file names one.
pub fn embed() {
    println!("cargo::rerun-if-changed=build.rs");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    let out = std::env::var("OUT_DIR").expect("cargo gives a build script OUT_DIR");
    let path = Path::new(&out).join("icon.res");
    std::fs::write(&path, resources(&sizes())).expect("the icon's resources are written");
    println!("cargo::rustc-link-arg-bins={}", path.display());
}

/// `look` with the star as the window's icon, and on Windows as its button's on the taskbar.
#[cfg(feature = "window")]
pub fn with_icon(look: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    let (small, large) = icons();
    let look = look.with_window_icon(small);
    #[cfg(windows)]
    let look = winit::platform::windows::WindowAttributesExtWindows::with_taskbar_icon(look, large);
    #[cfg(not(windows))]
    drop(large);
    look
}

/// The icon for a window, and the one for its button on the taskbar.
#[cfg(feature = "window")]
fn icons() -> (Option<winit::window::Icon>, Option<winit::window::Icon>) {
    #[cfg(windows)]
    {
        use winit::platform::windows::IconExtWindows;
        // Windows picks the size that suits the screen from the program's own icon.
        let own = |side: Option<u32>| {
            winit::window::Icon::from_resource(GROUP, side.map(|s| winit::dpi::PhysicalSize::new(s, s))).ok()
        };
        if let (Some(small), Some(large)) = (own(Some(32)), own(Some(256))) {
            return (Some(small), Some(large));
        }
    }
    let star = star();
    let icon = winit::window::Icon::from_rgba(star.rgba, star.size, star.size).ok();
    (icon.clone(), icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_star_is_made_at_every_size_as_a_png() {
        for (size, file) in sizes() {
            let mut reader = png::Decoder::new(std::io::Cursor::new(&file)).read_info().unwrap();
            let mut raw = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut raw).unwrap();
            assert_eq!((info.width, info.height, info.color_type), (size, size, png::ColorType::Rgba));
        }
    }

    #[test]
    fn smaller_keeps_a_solid_colour_and_the_clear_edges() {
        // Half red, half clear: what is red stays red, and the clear half's colour does not come into it.
        let mut rgba = Vec::new();
        for _y in 0..8 {
            for x in 0..8 {
                rgba.extend(if x < 4 { [200, 0, 0, 200] } else { [0, 0, 255, 0] });
            }
        }
        // Each new pixel covers two and two thirds of the old ones.
        let p = scaled(&Picture { size: 8, rgba }, 3);
        assert_eq!(&p.rgba[0..4], &[200, 0, 0, 200]);
        // The middle one covers as much red as clear.
        assert_eq!(&p.rgba[4..8], &[200, 0, 0, 100]);
        assert_eq!(&p.rgba[8..12], &[0, 0, 0, 0]);
    }

    #[test]
    fn the_resource_file_holds_the_group_and_each_icon() {
        let sizes = sizes();
        let res = resources(&sizes);
        assert_eq!(res.len() % 4, 0);
        // Walk the entries: the empty one, the icons, then the group.
        let mut at = 0;
        let mut seen = Vec::new();
        while at < res.len() {
            let word = |i: usize| u32::from_le_bytes(res[at + i..at + i + 4].try_into().unwrap());
            let half = |i: usize| u16::from_le_bytes(res[at + i..at + i + 2].try_into().unwrap());
            let (len, header) = (word(0) as usize, word(4) as usize);
            assert_eq!((header, half(8), half(12)), (32, 0xFFFF, 0xFFFF));
            seen.push((half(10), half(14), len));
            at += (header + len).next_multiple_of(4);
        }
        assert_eq!(at, res.len());
        assert_eq!(seen[0], (0, 0, 0));
        for (n, (_, png)) in sizes.iter().enumerate() {
            assert_eq!(seen[n + 1], (RT_ICON, n as u16 + 1, png.len()));
        }
        assert_eq!(seen.last().unwrap(), &(RT_GROUP_ICON, GROUP, 6 + 14 * SIZES.len()));
    }
}
