//! App icon pipeline (`cargo xtask icons`): `assets/icons/orpheus-1024.png` → PNG sizes,
//! `orpheus.ico` and (macOS only) `orpheus.icns`. The generated files are committed so that
//! Linux/Windows packaging never needs `sips`/`iconutil`.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::util::{run, workspace_root};

/// Square PNG sizes kept in `assets/icons/` (hicolor theme + ICO + iconset).
pub const PNG_SIZES: [u32; 8] = [16, 32, 48, 64, 128, 256, 512, 1024];
/// Sizes embedded in the `.ico` (256 is the largest ICO entry).
pub const ICO_SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];

pub fn icons_dir() -> PathBuf {
    workspace_root().join("assets/icons")
}

pub fn png_path(size: u32) -> PathBuf {
    icons_dir().join(format!("orpheus-{size}.png"))
}

/// Width and height from a PNG's IHDR chunk.
pub fn png_dimensions(png: &[u8]) -> Result<(u32, u32)> {
    const SIG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if png.len() < 24 || &png[..8] != SIG || &png[12..16] != b"IHDR" {
        bail!("not a PNG file");
    }
    let be = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
    Ok((be(16), be(20)))
}

/// Windows `.ico` containing the given PNG images (PNG-in-ICO, Vista+). Each image must be
/// square and at most 256 px.
pub fn build_ico(pngs: &[Vec<u8>]) -> Result<Vec<u8>> {
    if pngs.is_empty() || pngs.len() > usize::from(u16::MAX) {
        bail!("an ICO needs 1..=65535 images");
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&u16::try_from(pngs.len())?.to_le_bytes());
    let mut offset = 6 + 16 * pngs.len();
    for png in pngs {
        let (w, h) = png_dimensions(png)?;
        if w != h || w == 0 || w > 256 {
            bail!("ICO images must be square, 1..=256 px (got {w}x{h})");
        }
        // 256 is stored as 0.
        let dim = u8::try_from(w % 256)?;
        out.extend_from_slice(&[dim, dim, 0, 0]); // w, h, palette, reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&u32::try_from(png.len())?.to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset)?.to_le_bytes());
        offset += png.len();
    }
    for png in pngs {
        out.extend_from_slice(png);
    }
    Ok(out)
}

/// `(file name, pixel size)` entries of a macOS `.iconset` directory.
pub fn iconset_entries() -> Vec<(String, u32)> {
    let mut v = Vec::new();
    for base in [16u32, 32, 128, 256, 512] {
        v.push((format!("icon_{base}x{base}.png"), base));
        v.push((format!("icon_{base}x{base}@2x.png"), base * 2));
    }
    v
}

fn sips_resize(src: &Path, size: u32, dst: &Path) -> Result<()> {
    run(Command::new("sips")
        .args(["-z", &size.to_string(), &size.to_string()])
        .arg(src)
        .arg("--out")
        .arg(dst))
}

/// `cargo xtask icons`.
pub fn regenerate(args: &[String]) -> Result<()> {
    if let Some(bad) = args.first() {
        bail!("icons takes no options (got `{bad}`)");
    }
    let master = png_path(1024);
    if !master.is_file() {
        bail!("{} is missing", master.display());
    }
    let have_sips = crate::util::which("sips").is_some();
    if have_sips {
        for size in PNG_SIZES.iter().filter(|s| **s != 1024) {
            sips_resize(&master, *size, &png_path(*size))?;
        }
    } else {
        println!("icons: `sips` not found — keeping the committed PNG sizes");
    }
    let mut pngs = Vec::new();
    for size in ICO_SIZES {
        let p = png_path(size);
        pngs.push(std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?);
    }
    let ico = icons_dir().join("orpheus.ico");
    std::fs::write(&ico, build_ico(&pngs)?)?;
    println!("icons: wrote {}", ico.display());

    if have_sips && crate::util::which("iconutil").is_some() {
        let set = std::env::temp_dir().join(format!("orpheus-{}.iconset", std::process::id()));
        let _ = std::fs::remove_dir_all(&set);
        std::fs::create_dir_all(&set)?;
        for (name, size) in iconset_entries() {
            sips_resize(&master, size, &set.join(name))?;
        }
        let icns = icons_dir().join("orpheus.icns");
        let res = run(Command::new("iconutil")
            .args(["-c", "icns"])
            .arg(&set)
            .arg("-o")
            .arg(&icns));
        let _ = std::fs::remove_dir_all(&set);
        res?;
        println!("icons: wrote {}", icns.display());
    } else {
        println!("icons: iconutil not found — orpheus.icns not regenerated (macOS only)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_png(w: u32, h: u32, extra: usize) -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend(std::iter::repeat_n(0u8, extra));
        v
    }

    #[test]
    fn bld_20_ico_header_directory_and_offsets() {
        let a = fake_png(16, 16, 5);
        let b = fake_png(256, 256, 9);
        let ico = build_ico(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        // entry 0: 16x16, 32 bpp, size, offset 6+32
        assert_eq!(&ico[6..8], &[16, 16]);
        assert_eq!(&ico[12..14], &32u16.to_le_bytes());
        assert_eq!(&ico[14..18], &u32::try_from(a.len()).unwrap().to_le_bytes());
        assert_eq!(&ico[18..22], &38u32.to_le_bytes());
        // entry 1: 256 stored as 0
        assert_eq!(&ico[22..24], &[0, 0]);
        let off1 = usize::try_from(u32::from_le_bytes(ico[34..38].try_into().unwrap())).unwrap();
        assert_eq!(off1, 38 + a.len());
        assert_eq!(&ico[off1..], &b[..]);
    }

    #[test]
    fn bld_20_ico_rejects_bad_images() {
        assert!(build_ico(&[]).is_err());
        assert!(build_ico(&[fake_png(32, 16, 0)]).is_err());
        assert!(build_ico(&[fake_png(512, 512, 0)]).is_err());
        assert!(build_ico(&[b"not a png at all, really".to_vec()]).is_err());
    }

    #[test]
    fn bld_20_iconset_has_ten_entries_with_retina_sizes() {
        let e = iconset_entries();
        assert_eq!(e.len(), 10);
        assert!(e.contains(&("icon_512x512@2x.png".to_owned(), 1024)));
        assert!(e.contains(&("icon_16x16.png".to_owned(), 16)));
    }

    #[test]
    fn bld_20_committed_icon_assets_are_consistent() {
        for size in PNG_SIZES {
            let png = std::fs::read(png_path(size)).unwrap();
            assert_eq!(png_dimensions(&png).unwrap(), (size, size));
        }
        let ico = std::fs::read(icons_dir().join("orpheus.ico")).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert_eq!(
            u16::from_le_bytes([ico[4], ico[5]]) as usize,
            ICO_SIZES.len()
        );
    }
}
