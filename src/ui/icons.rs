use rune::{Pixels, TrayIcon};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

pub const APP_ICON_SVG: &str = include_str!("../../assets/icons/passgui.svg");
pub const TRAY_ICON_SVG: &str = include_str!("../../assets/icons/passgui-tray.svg");
pub const TRAY_ICON_ACTIVE_SVG: &str = include_str!("../../assets/icons/passgui-tray-active.svg");
/// macOS menu-bar template images (alpha only; AppKit tints them for light and dark menu bars).
pub const TRAY_ICON_MACOS_SVG: &str = include_str!("../../assets/icons/passgui-tray-macos.svg");
pub const TRAY_ICON_MACOS_ACTIVE_SVG: &str =
    include_str!("../../assets/icons/passgui-tray-macos-active.svg");

/// Rasterizes an SVG string into straight-alpha RGBA8 pixels at `size x size`.
pub fn rasterize_svg_rgba(svg_str: &str, size: u32) -> Result<Vec<u8>, String> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg_str, &opt)
        .map_err(|e| format!("failed to parse SVG: {e}"))?;
    let mut pixmap =
        tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("invalid icon size {size}"))?;
    let sx = size as f32 / tree.size().width();
    let sy = size as f32 / tree.size().height();
    let transform = tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // tiny-skia stores premultiplied RGBA; convert to straight RGBA for TrayIcon.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u16;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u16 * 255) / a).min(255) as u8;
            px[1] = ((px[1] as u16 * 255) / a).min(255) as u8;
            px[2] = ((px[2] as u16 * 255) / a).min(255) as u8;
        }
    }
    Ok(rgba)
}

/// The full-bleed brand tile (the tray artwork), rasterized once at a size that stays sharp
/// up to ~96 pt on 2x displays. Used for the sidebar logo and the empty-state hero.
pub fn brand_mark_pixels() -> &'static Pixels {
    static ICON: OnceLock<Pixels> = OnceLock::new();
    ICON.get_or_init(|| {
        const SIZE: u32 = 192;
        let rgba = rasterize_svg_rgba(TRAY_ICON_SVG, SIZE)
            .unwrap_or_else(|_| vec![0u8; (SIZE * SIZE * 4) as usize]);
        Pixels::from_rgba(SIZE, SIZE, rgba)
    })
}

pub fn tray_icon(active: bool) -> TrayIcon {
    const SIZE: u32 = 44;
    let macos = cfg!(target_os = "macos");
    let svg = match (macos, active) {
        (true, true) => TRAY_ICON_MACOS_ACTIVE_SVG,
        (true, false) => TRAY_ICON_MACOS_SVG,
        (false, true) => TRAY_ICON_ACTIVE_SVG,
        (false, false) => TRAY_ICON_SVG,
    };
    let rgba =
        rasterize_svg_rgba(svg, SIZE).unwrap_or_else(|_| vec![0u8; (SIZE * SIZE * 4) as usize]);
    TrayIcon::rgba(SIZE, SIZE, rgba).template(macos)
}

/// Exports a macOS `.iconset` folder (feed it to `iconutil -c icns`) from the app SVG.
///
/// The SVG's rounded square fills 448 of its 512 units; macOS icons sit on Apple's 1024 grid
/// with an 824-unit body, so the artwork is scaled to that body and centred, leaving the
/// standard transparent margin that keeps passGUI the same size as other Dock icons.
pub fn export_macos_iconset(out_dir: &Path) -> Result<(), String> {
    const BODY: f32 = 448.0;
    const CENTRE: f32 = 256.0;
    const MAC_BODY_RATIO: f32 = 824.0 / 1024.0;
    fs::create_dir_all(out_dir).map_err(|e| format!("create_dir_all: {e}"))?;
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(APP_ICON_SVG, &opt)
        .map_err(|e| format!("parse app svg: {e}"))?;
    for base in [16u32, 32, 128, 256, 512] {
        for scale in [1u32, 2] {
            let size = base * scale;
            let mut pixmap =
                tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("invalid size {size}"))?;
            let k = size as f32 * MAC_BODY_RATIO / BODY;
            let offset = size as f32 / 2.0 - CENTRE * k;
            let transform = tiny_skia::Transform::from_row(k, 0.0, 0.0, k, offset, offset);
            resvg::render(&tree, transform, &mut pixmap.as_mut());
            let name = if scale == 1 {
                format!("icon_{base}x{base}.png")
            } else {
                format!("icon_{base}x{base}@2x.png")
            };
            let png_path = out_dir.join(name);
            pixmap
                .save_png(&png_path)
                .map_err(|e| format!("save_png {}: {e}", png_path.display()))?;
        }
    }
    Ok(())
}

/// Exports multi-resolution PNG icons from the hand-crafted SVG for `.deb` and AppImage packaging.
pub fn export_hicolor_icons(out_root: &Path) -> Result<(), String> {
    let sizes = [32u32, 64, 128, 256, 512];
    for size in sizes {
        let dir = out_root.join(format!("{size}x{size}")).join("apps");
        fs::create_dir_all(&dir).map_err(|e| format!("create_dir_all: {e}"))?;
        let opt = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_str(APP_ICON_SVG, &opt)
            .map_err(|e| format!("parse app svg: {e}"))?;
        let mut pixmap =
            tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("invalid size {size}"))?;
        let sx = size as f32 / tree.size().width();
        let sy = size as f32 / tree.size().height();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(sx, sy),
            &mut pixmap.as_mut(),
        );
        let png_path = dir.join("passgui.png");
        pixmap
            .save_png(&png_path)
            .map_err(|e| format!("save_png {}: {e}", png_path.display()))?;
    }
    let scalable_dir = out_root.join("scalable").join("apps");
    fs::create_dir_all(&scalable_dir).map_err(|e| format!("create_dir_all scalable: {e}"))?;
    fs::write(scalable_dir.join("passgui.svg"), APP_ICON_SVG)
        .map_err(|e| format!("write scalable svg: {e}"))?;
    Ok(())
}
