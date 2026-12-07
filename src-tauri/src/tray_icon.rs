//! Menü çubuğu ikonu: kalkan şekli, çalışma anında çizilir ve template image olarak
//! verilir (macOS açık/koyu menü çubuğuna göre rengi kendisi ayarlar).
//! Bağlı: dolu kalkan, bağlanıyor: yarı dolu, bağlı değil: sadece çerçeve.

use tauri::image::Image;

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

pub fn render(glyph: TrayGlyph) -> Image<'static> {
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let a = (coverage(px, py, glyph) * 255.0).round() as u8;
            rgba.extend_from_slice(&[0, 0, 0, a]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}
