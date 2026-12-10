//! Software rendering of ghost cursors into a `tiny-skia` pixmap.
//!
//! Kept free of Wayland types so it can be tested off-screen: the Wayland side only decides
//! *which* output a pixmap belongs to (`origin`, `size`, `scale`) and copies the pixels out.
//! Ghost coordinates are device-local logical px; `origin` is the output's logical position in
//! the same space, so `ghost.at - origin` is the position on that output's surface.

// Pixel math mixes f64 geometry with integer pixmap sizes; values are tiny and clamped first.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use cc_core::{Ghost, Point};
use fontdue::{Font, FontSettings};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Bundled label font (Liberation Sans Bold, SIL OFL 1.1; license next to the file).
const FONT_BYTES: &[u8] = include_bytes!("../assets/LiberationSans-Bold.ttf");
/// Label height in logical px.
const LABEL_PX: f32 = 13.0;
/// Longest label drawn, in characters.
const LABEL_MAX_CHARS: usize = 32;
/// Label offset from the arrow tip (logical px), when drawn to the right of the arrow.
const LABEL_DX: f64 = 14.0;
/// Label offset below the tip (logical px).
const LABEL_DY: f64 = 14.0;
/// Arrow outline, tip at (0, 0): the classic pointer shape, about 12 x 19 logical px.
const ARROW: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 16.0),
    (4.0, 12.0),
    (7.5, 19.0),
    (10.0, 18.0),
    (6.5, 11.0),
    (12.0, 11.0),
];

/// Loads the bundled label font.
///
/// # Errors
/// Only if the bundled font file is corrupt.
pub(crate) fn load_font() -> anyhow::Result<Font> {
    Font::from_bytes(FONT_BYTES, FontSettings::default())
        .map_err(|e| anyhow::anyhow!("bundled overlay font is invalid: {e}"))
}

/// The ghosts whose position lies on the output at `origin` with logical `size`
/// (half-open, like `Rect`). Used to draw per output and to skip redraws of unchanged outputs.
pub(crate) fn ghosts_on(ghosts: &[Ghost], origin: Point, size: (u32, u32)) -> Vec<Ghost> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    ghosts
        .iter()
        .filter(|g| {
            g.at.x >= origin.x
                && g.at.x < origin.x + w
                && g.at.y >= origin.y
                && g.at.y < origin.y + h
        })
        .cloned()
        .collect()
}

/// Renders the ghosts on one output into a transparent premultiplied-RGBA pixmap of
/// `size * scale` pixels. `None` only for a zero-sized output.
pub(crate) fn render(
    font: &Font,
    ghosts: &[Ghost],
    origin: Point,
    size: (u32, u32),
    scale: u32,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(size.0 * scale, size.1 * scale)?;
    for g in ghosts_on(ghosts, origin, size) {
        let s = f64::from(scale);
        let (x, y) = ((g.at.x - origin.x) * s, (g.at.y - origin.y) * s);
        draw_arrow(&mut pixmap, g.color, x as f32, y as f32, s as f32);
        draw_label(font, &mut pixmap, &g, (x, y), s);
    }
    Some(pixmap)
}

/// Black or white, whichever contrasts with `color`.
fn contrast(color: [u8; 3]) -> [u8; 3] {
    let lum =
        0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);
    if lum > 140.0 {
        [0, 0, 0]
    } else {
        [255, 255, 255]
    }
}

/// Draws the arrow with its tip at pixel (`x`, `y`).
fn draw_arrow(pixmap: &mut Pixmap, color: [u8; 3], x: f32, y: f32, scale: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(ARROW[0].0, ARROW[0].1);
    for &(px, py) in &ARROW[1..] {
        pb.line_to(px, py);
    }
    pb.close();
    let Some(path) = pb.finish() else { return };
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, x, y);

    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let o = contrast(color);
    paint.set_color_rgba8(o[0], o[1], o[2], 255);
    let stroke = Stroke {
        width: 1.5,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, transform, None);
    paint.set_color_rgba8(color[0], color[1], color[2], 255);
    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
}

/// Draws the outlined name next to the arrow, flipped to its left when it would leave the surface.
fn draw_label(font: &Font, pixmap: &mut Pixmap, ghost: &Ghost, tip: (f64, f64), scale: f64) {
    let text: String = ghost.name.chars().take(LABEL_MAX_CHARS).collect();
    if text.trim().is_empty() {
        return;
    }
    let px = LABEL_PX * scale as f32;
    let Some(lm) = font.horizontal_line_metrics(px) else {
        return;
    };
    // Lay the glyphs out on one baseline, starting at pen x = 0.
    let mut glyphs = Vec::new();
    let mut pen = 0.0_f32;
    for c in text.chars() {
        let (m, cov) = font.rasterize(c, px);
        glyphs.push((pen, m, cov));
        pen += m.advance_width;
    }
    let width = f64::from(pen);
    let mut left = tip.0 + LABEL_DX * scale;
    if left + width > f64::from(pixmap.width()) {
        left = tip.0 - 2.0 * scale - width;
    }
    let baseline = tip.1 + LABEL_DY * scale + f64::from(lm.ascent);
    let outline = contrast(ghost.color);
    let r = scale.ceil() as i32;
    let ring = [
        (-r, -r),
        (0, -r),
        (r, -r),
        (-r, 0),
        (r, 0),
        (-r, r),
        (0, r),
        (r, r),
    ];
    for (color, offsets) in [(outline, &ring[..]), (ghost.color, &[(0, 0)][..])] {
        for &(dx, dy) in offsets {
            for (pen_x, m, cov) in &glyphs {
                let gx = (left + f64::from(*pen_x)).round() as i32 + m.xmin + dx;
                let gy = baseline.round() as i32 - m.height as i32 - m.ymin + dy;
                blit(pixmap, cov, m.width, (gx, gy), color);
            }
        }
    }
}

/// Source-over blends a coverage mask (`w` px wide) tinted with `color` at pixel (`x`, `y`).
fn blit(pixmap: &mut Pixmap, cov: &[u8], w: usize, (x, y): (i32, i32), color: [u8; 3]) {
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let stride = pw as usize;
    let data = pixmap.pixels_mut();
    for (i, &c) in cov.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let (px, py) = (x + (i % w) as i32, y + (i / w) as i32);
        if px < 0 || py < 0 || px >= pw || py >= ph {
            continue;
        }
        let dst = &mut data[py as usize * stride + px as usize];
        let a = u32::from(c);
        let inv = 255 - a;
        // Premultiplied source-over, all channels in 0..=255.
        let mix = |s: u8, d: u8| ((u32::from(s) * a + u32::from(d) * inv + 127) / 255) as u8;
        let alpha = mix(255, dst.alpha());
        *dst = tiny_skia::PremultipliedColorU8::from_rgba(
            mix(color[0], dst.red()),
            mix(color[1], dst.green()),
            mix(color[2], dst.blue()),
            alpha,
        )
        .unwrap_or(*dst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::DeviceId;

    /// A ghost named `name` with the given color at (`x`, `y`).
    fn ghost(name: &str, color: [u8; 3], x: f64, y: f64) -> Ghost {
        Ghost {
            id: DeviceId([7; 32]),
            name: name.into(),
            color,
            at: Point::new(x, y),
        }
    }

    /// RGBA of pixel (`x`, `y`) (premultiplied).
    fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).expect("in bounds");
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    /// Number of non-transparent pixels in the columns `xs` of `p`.
    fn painted(p: &Pixmap, xs: std::ops::Range<u32>) -> usize {
        (0..p.height())
            .flat_map(|y| xs.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| px(p, x, y)[3] > 0)
            .count()
    }

    /// Output origin at the canvas origin, 400x300.
    const ORIGIN: Point = Point::new(0.0, 0.0);

    #[test]
    fn arrow_body_has_ghost_color_and_rest_is_transparent() {
        let font = load_font().unwrap();
        let g = ghost("", [200, 30, 60], 100.0, 100.0);
        let p = render(&font, &[g], ORIGIN, (400, 300), 1).unwrap();
        assert_eq!(px(&p, 102, 106), [200, 30, 60, 255]);
        assert_eq!(px(&p, 10, 10), [0, 0, 0, 0]);
        assert_eq!(px(&p, 300, 250), [0, 0, 0, 0]);
    }

    #[test]
    fn label_is_drawn_right_of_the_arrow() {
        let font = load_font().unwrap();
        let bare = render(
            &font,
            &[ghost("", [200, 30, 60], 100.0, 100.0)],
            ORIGIN,
            (400, 300),
            1,
        )
        .unwrap();
        let named = render(
            &font,
            &[ghost("bob", [200, 30, 60], 100.0, 100.0)],
            ORIGIN,
            (400, 300),
            1,
        )
        .unwrap();
        assert_eq!(painted(&bare, 114..200), 0);
        assert!(painted(&named, 114..200) > 40);
        // The outline contrasts with the (dark) label color, so both colors show up.
        let colors: std::collections::HashSet<[u8; 4]> = (0..300)
            .flat_map(|y| (114..200).map(move |x| (x, y)))
            .map(|(x, y)| px(&named, x, y))
            .collect();
        assert!(colors.contains(&[200, 30, 60, 255]));
        assert!(colors.contains(&[255, 255, 255, 255]));
    }

    #[test]
    fn label_flips_left_near_the_right_edge() {
        let font = load_font().unwrap();
        let p = render(
            &font,
            &[ghost("alice", [10, 200, 10], 385.0, 100.0)],
            ORIGIN,
            (400, 300),
            1,
        )
        .unwrap();
        assert!(
            painted(&p, 330..384) > 40,
            "label should sit left of the tip"
        );
    }

    #[test]
    fn ghost_lands_only_on_its_own_output() {
        let font = load_font().unwrap();
        let second = Point::new(1920.0, 0.0);
        let g = [ghost("", [1, 2, 3], 2000.0, 50.0)];
        let on_first = render(&font, &g, ORIGIN, (1920, 1080), 1).unwrap();
        let on_second = render(&font, &g, second, (1920, 1080), 1).unwrap();
        assert_eq!(painted(&on_first, 0..1920), 0);
        assert_eq!(px(&on_second, 82, 56), [1, 2, 3, 255]);
        assert_eq!(ghosts_on(&g, ORIGIN, (1920, 1080)), Vec::<Ghost>::new());
        assert_eq!(ghosts_on(&g, second, (1920, 1080)), g.to_vec());
    }

    #[test]
    fn output_edges_are_half_open() {
        let g = [ghost("", [1, 2, 3], 1920.0, 0.0)];
        assert_eq!(ghosts_on(&g, ORIGIN, (1920, 1080)), Vec::<Ghost>::new());
        assert_eq!(
            ghosts_on(&g, Point::new(1920.0, 0.0), (1920, 1080)).len(),
            1
        );
    }

    #[test]
    fn scale_doubles_the_pixmap_and_the_arrow() {
        let font = load_font().unwrap();
        let p = render(
            &font,
            &[ghost("", [9, 9, 250], 50.0, 50.0)],
            ORIGIN,
            (400, 300),
            2,
        )
        .unwrap();
        assert_eq!((p.width(), p.height()), (800, 600));
        assert_eq!(px(&p, 104, 112), [9, 9, 250, 255]);
    }

    #[test]
    fn zero_sized_output_renders_nothing() {
        let font = load_font().unwrap();
        assert!(render(&font, &[], ORIGIN, (0, 10), 1).is_none());
    }
}
