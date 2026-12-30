//! The tray icon, drawn in code: a disc whose color follows the stability
//! index (green, amber, red) with a white pulse line across it, the same
//! design as `assets/stabilog.svg`.

/// Green at 8 and above, amber from 5, red below.
pub fn color_for(index: f64) -> [u8; 3] {
    if index >= 8.0 {
        [0x2e, 0x9d, 0x5b]
    } else if index >= 5.0 {
        [0xe0, 0x9a, 0x1b]
    } else {
        [0xd2, 0x3f, 0x3f]
    }
}

/// The pulse line, in a 0..1 square.
const PULSE: [(f64, f64); 6] = [
    (0.16, 0.55),
    (0.36, 0.55),
    (0.46, 0.30),
    (0.58, 0.75),
    (0.68, 0.55),
    (0.84, 0.55),
];

/// An icon `size` pixels square as ARGB32 bytes in network order (what the
/// StatusNotifierItem protocol expects), with 4x4 supersampling for smooth
/// edges.
pub fn pixmap(size: i32, color: [u8; 3]) -> Vec<u8> {
    let s = size as f64;
    let line = (s * 0.09).max(1.6);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut disc, mut white) = (0.0, 0.0);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / 4.0;
                    let py = y as f64 + (sy as f64 + 0.5) / 4.0;
                    let (dx, dy) = (px - s / 2.0, py - s / 2.0);
                    if dx * dx + dy * dy <= (s / 2.0 - 0.5).powi(2) {
                        disc += 1.0 / 16.0;
                        let near = PULSE.windows(2).any(|w| {
                            distance((px, py), (w[0].0 * s, w[0].1 * s), (w[1].0 * s, w[1].1 * s))
                                <= line / 2.0
                        });
                        if near {
                            white += 1.0 / 16.0;
                        }
                    }
                }
            }
            let mix = |c: u8| -> u8 {
                if disc == 0.0 {
                    return 0;
                }
                let w = white / disc;
                (c as f64 * (1.0 - w) + 255.0 * w).round() as u8
            };
            data.extend_from_slice(&[
                (disc * 255.0).round() as u8,
                mix(color[0]),
                mix(color[1]),
                mix(color[2]),
            ]);
        }
    }
    data
}

/// Distance from a point to a line segment.
fn distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let len2 = vx * vx + vy * vy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * vx, a.1 + t * vy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_clear_and_the_middle_is_drawn() {
        let size = 32;
        let data = pixmap(size, color_for(9.0));
        assert_eq!(data.len(), 32 * 32 * 4);
        assert_eq!(data[0], 0); // top-left corner: transparent
        let at = |x: i32, y: i32| {
            &data[((y * size + x) * 4) as usize..((y * size + x) * 4 + 4) as usize]
        };
        assert_eq!(at(16, 26), &[255, 0x2e, 0x9d, 0x5b]); // disc, below the line
        assert_eq!(at(8, 17), &[255, 255, 255, 255]); // on the pulse line
    }

    #[test]
    fn colors_follow_the_index() {
        assert_ne!(color_for(9.0), color_for(6.0));
        assert_ne!(color_for(6.0), color_for(2.0));
    }
}
