//! Menü çubuğu / sistem tepsisi ikonu: kalkan şekli, çalışma anında çizilir.
//! Bağlı: dolu kalkan, bağlanıyor: yarı dolu, bağlı değil: sadece çerçeve.
//! Durum ayrıca renkle gösterilir; macOS'ta da renkli olduğu için template image kullanılmaz.

use tauri::image::Image;
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::Runtime;

/// 18pt menü çubuğu ikonu, @2x
const SIZE: u32 = 36;
const SUPERSAMPLE: u32 = 4;
const STROKE: f32 = 2.6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrayGlyph {
    Off,
    Busy,
    On,
}

/// Kalkanın içinde mi: üstte düz omuzlar, altta sivri uç (0..1 koordinatlar)
fn inside_shield(x: f32, y: f32, inset: f32) -> bool {
    let (left, right, top, bottom) = (0.2 + inset, 0.8 - inset, 0.1 + inset, 0.92 - inset);
    if y < top || y > bottom || x < left || x > right {
        return false;
    }
    let cx = 0.5;
    let shoulder = 0.55; // bu yükseklikten sonra kenarlar uca doğru daralır
    if y <= shoulder {
        return true;
    }
    let t = (y - shoulder) / (bottom - shoulder);
    let half = (right - left) / 2.0 * (1.0 - t * t);
    (x - cx).abs() <= half
}

fn coverage(px: u32, py: u32, glyph: TrayGlyph) -> f32 {
    let inset = STROKE / SIZE as f32;
    let mut hits = 0u32;
    for sy in 0..SUPERSAMPLE {
        for sx in 0..SUPERSAMPLE {
            let x = (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / SIZE as f32;
            let y = (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / SIZE as f32;
            if !inside_shield(x, y, 0.0) {
                continue;
            }
            let in_stroke = !inside_shield(x, y, inset);
            let filled = match glyph {
                TrayGlyph::On => true,
                TrayGlyph::Busy => y > 0.55, // alt yarı dolu
                TrayGlyph::Off => false,
            };
            if in_stroke || filled {
                hits += 1;
            }
        }
    }
    hits as f32 / (SUPERSAMPLE * SUPERSAMPLE) as f32
}

/// Bağlı yeşil, bağlanıyor sarı, bağlı değil kırmızı; açık ve koyu çubukta okunur tonlar
fn color_of(glyph: TrayGlyph) -> [u8; 3] {
    match glyph {
        TrayGlyph::On => [0x30, 0xc7, 0x5e],
        TrayGlyph::Busy => [0xff, 0xa5, 0x0a],
        TrayGlyph::Off => [0xff, 0x45, 0x3a],
    }
}

fn render_rgb(glyph: TrayGlyph, rgb: [u8; 3]) -> Image<'static> {
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let a = (coverage(px, py, glyph) * 255.0).round() as u8;
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

pub fn with_initial<R: Runtime>(builder: TrayIconBuilder<R>, glyph: TrayGlyph) -> TrayIconBuilder<R> {
    builder.icon(render_rgb(glyph, color_of(glyph)))
}

pub fn apply<R: Runtime>(tray: &TrayIcon<R>, glyph: TrayGlyph) -> tauri::Result<()> {
    tray.set_icon(Some(render_rgb(glyph, color_of(glyph))))
}
