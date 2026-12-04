use rune::{Pixels, TrayIcon};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

pub const APP_ICON_SVG: &str = include_str!("../../assets/icons/passgui.svg");
pub const TRAY_ICON_SVG: &str = include_str!("../../assets/icons/passgui-tray.svg");
pub const TRAY_ICON_ACTIVE_SVG: &str = include_str!("../../assets/icons/passgui-tray-active.svg");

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
    let svg = if active {
        TRAY_ICON_ACTIVE_SVG
    } else {
        TRAY_ICON_SVG
    };
    let rgba =
        rasterize_svg_rgba(svg, SIZE).unwrap_or_else(|_| vec![0u8; (SIZE * SIZE * 4) as usize]);
    TrayIcon::rgba(SIZE, SIZE, rgba)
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
