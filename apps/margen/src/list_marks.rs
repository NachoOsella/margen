//! Live Preview's list marks: task checkboxes and bullet dots, drawn as small images that sit on
//! the text line in place of their source characters.
//!
//! A field pill's chip is as tall as its font's ascent and descent, so a task box drawn as a
//! chip reads as a tall bar and two tasks on adjacent lines nearly touch. An image in place of
//! the pill's label keeps the box square and centred on the lowercase letters, while the `[ ]`
//! or `-` bytes stay in the field for the caret, undo and copy.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, InlineImage, Pixels};

/// Device pixels per point the box is drawn at, so it stays sharp on a 2x or 3x display.
const RASTER: f32 = 4.0;

/// The look of one box: its side in points and the colours it uses.
#[derive(Clone, Copy)]
pub struct Look {
    pub side: f32,
    pub checked: bool,
    /// When true, draws Obsidian Material Gruvbox's sharp square box with an inset ring on check.
    pub square: bool,
    /// The ring of an empty box, and the fill of a ticked one.
    pub edge: Color,
    pub fill: Color,
    /// The tick drawn over the fill (or the inset frame color when `square` is true).
    pub ink: Color,
}

/// Side, whether ticked (`None` for a bullet), whether square, and the three colours.
type CacheKey = (u32, Option<(bool, bool)>, [u8; 4], [u8; 4], [u8; 4]);

thread_local! {
    static CACHE: RefCell<HashMap<CacheKey, Pixels>> = RefCell::new(HashMap::new());
}

/// The box for a task in text of `note_size` points: `look.side` points square plus a point of
/// room on each side, centred on the lowercase letters.
pub fn image(note_size: f32, look: Look) -> InlineImage {
    let side = look.side.max(6.0).round();
    let width = side + 2.0;
    // The middle of the lowercase letters sits about a third of the text size over the line.
    let middle = note_size * 0.32;
    let ascent = middle + side / 2.0;
    let descent = (side / 2.0 - middle).max(0.0);
    InlineImage::new(pixels(side, look), width, ascent, descent)
}

fn pixels(side: f32, look: Look) -> Pixels {
    let key = (
        side as u32,
        Some((look.checked, look.square)),
        rgba8(look.edge),
        rgba8(look.fill),
        rgba8(look.ink),
    );
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| draw(side, look))
            .clone()
    })
}

/// `color` as straight-alpha sRGB bytes, the encoding `Pixels` holds; `Color` is linear.
/// A bullet: a `color` dot as wide as the `-` it stands for in monospace text of `note_size`
/// points (`advance` points), centred on the lowercase letters.
pub fn bullet(note_size: f32, advance: f32, color: Color) -> InlineImage {
    // The same dot the reading view draws (`Theme::bullet_dot`).
    let dot = (note_size * 0.32).clamp(5.0, 8.0).round();
    let height = dot + 2.0;
    let middle = note_size * 0.32;
    let key = ((advance * 10.0) as u32, None, rgba8(color), [0; 4], [0; 4]);
    let pixels = CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| draw_dot(advance, height, dot, color))
            .clone()
    });
    InlineImage::new(
        pixels,
        advance,
        middle + height / 2.0,
        (height / 2.0 - middle).max(0.0),
    )
}

fn draw_dot(width: f32, height: f32, dot: f32, color: Color) -> Pixels {
    let (w, h) = (
        (width * RASTER).round() as u32,
        (height * RASTER).round() as u32,
    );
    let (cx, cy, r) = (w as f32 / 2.0, h as f32 / 2.0, dot * RASTER / 2.0);
    let [red, green, blue, _] = rgba8(color);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() - r;
            let alpha = coverage(d) * color.a;
            rgba.extend_from_slice(&[red, green, blue, (alpha * 255.0).round() as u8]);
        }
    }
    let out = Pixels::new();
    out.set(w, h, rgba);
    out
}

fn rgba8(color: Color) -> [u8; 4] {
    let hex = color.hex();
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0);
    [byte(1), byte(3), byte(5), byte(7)]
}

/// Rasterises the box with signed distances, so its rounded corners and tick are antialiased.
fn draw(side: f32, look: Look) -> Pixels {
    let width = ((side + 2.0) * RASTER).round() as u32;
    let height = (side * RASTER).round() as u32;
    let s = side * RASTER;
    let (cx, cy) = (width as f32 / 2.0, height as f32 / 2.0);
    let half = s / 2.0 - 0.5;
    let radius = if look.square {
        0.0
    } else {
        (side * 0.24).clamp(2.5, 4.0) * RASTER
    };
    let ring = if look.square { 1.1 } else { 1.4 } * RASTER;
    let inset_gap = 2.0 * RASTER;
    let stroke = 1.6 * RASTER;
    // The tick of the shared check icon, in the box's 16-unit square.
    let unit = s / 16.0;
    let origin = (cx - s / 2.0, cy - s / 2.0);
    let point = |x: f32, y: f32| (origin.0 + x * unit, origin.1 + y * unit);
    let tick = [point(4.2, 8.4), point(6.9, 11.0), point(11.9, 5.2)];
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = rounded_rect(px - cx, py - cy, half, radius);
            let inside = coverage(d);
            let (color, alpha) = if look.checked && look.square {
                // Sharp outer border + 2 px inset gap in page background + filled inner square,
                // matching Material Gruvbox's `box-shadow: inset 0 0 0 2px var(--background-primary)`.
                let outer_ring = coverage(-(d + ring));
                let inner_fill = coverage(d + ring + inset_gap);
                let fg = outer_ring.max(inner_fill);
                (mix(look.ink, look.fill, fg), inside * look.fill.a)
            } else if look.checked {
                let mark = coverage(
                    segment(px, py, tick[0], tick[1]).min(segment(px, py, tick[1], tick[2]))
                        - stroke / 2.0,
                );
                (mix(look.fill, look.ink, mark), inside * look.fill.a)
            } else {
                let band = inside * coverage(-(d + ring));
                (look.edge, band * look.edge.a)
            };
            let [r, g, b, _] = rgba8(color);
            rgba.extend_from_slice(&[r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]);
        }
    }
    let out = Pixels::new();
    out.set(width, height, rgba);
    out
}

/// How much of a pixel lies inside a shape whose edge is `d` pixels away (negative: inside).
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Signed distance from a point to a rounded square of half side `half` centred on the origin.
fn rounded_rect(x: f32, y: f32, half: f32, radius: f32) -> f32 {
    let qx = x.abs() - half + radius;
    let qy = y.abs() - half + radius;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// Distance from a point to the segment `a`-`b`.
fn segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - a.0 - t * dx).powi(2) + (py - a.1 - t * dy).powi(2)).sqrt()
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(checked: bool) -> Look {
        Look {
            side: 14.0,
            checked,
            square: false,
            edge: Color::WHITE,
            fill: Color::WHITE,
            ink: Color::BLACK,
        }
    }

    #[test]
    fn the_box_keeps_a_point_of_room_on_each_side() {
        let pixels = pixels(14.0, look(false));
        let (width, height) = pixels.size();
        assert_eq!(height, (14.0 * RASTER) as u32, "as tall as its side");
        assert_eq!(
            width,
            (16.0 * RASTER) as u32,
            "its side plus a point each way"
        );
    }

    #[test]
    fn an_empty_box_is_a_ring_and_a_ticked_one_is_filled() {
        let alpha_at = |pixels: &Pixels, x: u32, y: u32| {
            let (width, _) = pixels.size();
            pixels.rgba()[((y * width + x) * 4 + 3) as usize]
        };
        let empty = draw(14.0, look(false));
        let ticked = draw(14.0, look(true));
        let middle = (8 * RASTER as u32, 7 * RASTER as u32);
        let edge = (8 * RASTER as u32, 2);
        assert_eq!(alpha_at(&empty, middle.0, middle.1), 0, "empty inside");
        assert!(alpha_at(&empty, edge.0, edge.1) > 200, "a ring at the edge");
        assert_eq!(alpha_at(&ticked, middle.0, middle.1), 255, "filled inside");
    }
}
