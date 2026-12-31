// SPDX-License-Identifier: MPL-2.0
//! Software page curl. Both directions use the same geometry in reading
//! order. Only the folded leaf and its penumbra need per-pixel work.

use std::f32::consts::{FRAC_PI_2, PI};

type Pixel = [u8; 4];

pub struct Sheets<'a> {
    first: &'a [u8],
    second: &'a [u8],
    width: usize,
    height: usize,
    spread: bool,
}

impl<'a> Sheets<'a> {
    /// Two opaque, tightly packed RGBA snapshots in reading order.
    pub fn new(width: usize, first: &'a [u8], second: &'a [u8], spread: bool) -> Option<Self> {
        let stride = width.checked_mul(4)?;
        if width < 2
            || first.len() != second.len()
            || first.is_empty()
            || !first.len().is_multiple_of(stride)
        {
            return None;
        }
        Some(Self {
            height: first.len() / stride,
            width,
            first,
            second,
            spread,
        })
    }

    pub fn frame(&self, progress: f32, realistic: bool, corner: f32) -> Vec<u8> {
        let t = progress.clamp(0., 1.);
        if t == 0. {
            return self.first.to_vec();
        }
        if t == 1. {
            return self.second.to_vec();
        }

        let w = self.width;
        let h = self.height;
        let spine = if self.spread { w / 2 } else { 0 };
        let leaf = (w - spine) as f32;
        let lift = (PI * t).sin();
        let tilt = lift
            * corner.clamp(-1., 1.)
            * leaf.min(h as f32)
            * if realistic { 0.21 } else { 0.047 };
        let slope = -tilt / h as f32;
        let radius = (leaf * lift * if realistic { 0.135 } else { 0.044 }).max(0.5);
        let shadow = radius * 1.6 + 1.;
        let strength = if realistic { 1. } else { 0.62 };
        let intensity = lift.sqrt();
        let shadow_gain = -0.43 * strength;
        let flat_light = (0.085 * lift * strength) * intensity;
        let projection = 1. + slope * slope;
        let (first, _) = self.first.as_chunks::<4>();
        let (second, _) = self.second.as_chunks::<4>();
        // Sample the paper in the top margin. On a single page only a
        // hint of the ink should show through the unprinted reverse side.
        let paper = first[(h / 64) * w + spine + (w - spine) / 2];
        // Flat paper has the same lighting across the entire frame. Include
        // ink showing through the reverse side in each channel's lookup.
        let flat_ink: [[u8; 256]; 3] = std::array::from_fn(|channel| {
            std::array::from_fn(|ink| {
                let v = if self.spread {
                    ink as u8
                } else {
                    ((paper[channel] as usize * 15 + ink) / 16) as u8
                };
                shade([v; 4], flat_light)[0]
            })
        });
        let mut output = self.second.to_vec();
        let (pixels, _) = output.as_chunks_mut::<4>();
        for (y, row) in pixels.chunks_exact_mut(w).enumerate() {
            // A cylindrical fold consumes pi*r of paper. Its projected
            // silhouette is one radius beyond the end of the flat section.
            let axis = w as f32 - leaf * t - tilt * ((y as f32 + 0.5) / h as f32 - 0.5);
            let flat = axis - FRAC_PI_2 * radius;
            let edge = flat + radius;
            let tip = 2. * axis - w as f32;
            let front = tip.max(spine as f32).clamp(0., w as f32) as usize;
            row[..front].copy_from_slice(&first[y * w..y * w + front]);
            let start = (tip - shadow).max(0.) as usize;
            let end = ((edge + shadow).ceil() as usize).min(w);
            for (x, px) in row.iter_mut().enumerate().take(end).skip(start) {
                let u = x as f32 + 0.5;
                let distance = (tip - u).max(u - edge);
                if distance >= 0.5 {
                    let fade = (1. - distance / shadow).max(0.);
                    *px = shade(*px, shadow_gain * fade * fade * intensity);
                    continue;
                }
                // Reflect around the slanted fold, unrolling the curved
                // portion back to its arc length for the source sample.
                // Most of the reverse side is flat. Only the narrow bend
                // needs the inverse sine and specular highlight.
                let uniform = u <= flat && u - tip >= 1.2;
                let (unroll, light) = if uniform {
                    (0., flat_light)
                } else {
                    let bend = ((u - flat) / radius).clamp(0., 1.);
                    let glint = (1. - ((bend - 0.56) * 2.4).abs()).max(0.);
                    let light = 0.085 * lift + 0.18 * glint * glint - 0.38 * bend.powi(4);
                    let rim = (1.2 - (u - tip)).max(0.) * 0.24;
                    (
                        radius * (bend.asin() - bend),
                        (light * strength + rim) * intensity,
                    )
                };
                let travel = (2. * (axis - u) - unroll) / projection;
                let sx = u + travel;
                let sy = y as f32 + 0.5 - slope * travel;
                let mut back = if sy < 0. || sy >= h as f32 || sx < 0. || sx >= w as f32 {
                    paper
                } else if self.spread && realistic {
                    sample(second, w, h, w as f32 - sx, sy)
                } else if self.spread {
                    second[sy as usize * w + (w - 1 - sx as usize)]
                } else {
                    first[sy as usize * w + sx as usize]
                };
                if uniform {
                    for i in 0..3 {
                        back[i] = flat_ink[i][back[i] as usize];
                    }
                    if !self.spread {
                        back[3] = paper[3];
                    }
                    *px = back;
                    continue;
                }
                if !self.spread {
                    for i in 0..3 {
                        back[i] = ((paper[i] as u16 * 15 + back[i] as u16) / 16) as u8;
                    }
                    back[3] = paper[3];
                }
                let mut fold = shade(back, light);
                // Blend the one-pixel silhouette against its own shadow.
                // Subpixel coverage keeps a slowly dragged edge steady.
                if distance > -0.5 {
                    let beneath = shade(*px, shadow_gain * intensity);
                    let weight = (0.5 + distance).min(1.);
                    for i in 0..3 {
                        let c = f32::from(fold[i]);
                        fold[i] = (c + (f32::from(beneath[i]) - c) * weight).round() as u8;
                    }
                }
                *px = fold;
            }
        }
        output
    }
}

// Sample around pixel centers so the text on the tilted page moves
// continuously between rows. Most samples lie entirely on blank paper.
fn sample(pixels: &[Pixel], width: usize, height: usize, x: f32, y: f32) -> Pixel {
    let (x, y) = ((x - 0.5).max(0.), (y - 0.5).max(0.));
    let (ix, iy) = (x as usize, y as usize);
    let off = iy * width + ix;
    let a = pixels[off];
    if ix + 1 >= width || iy + 1 >= height {
        return a;
    }
    let [b, c, d] = [
        pixels[off + 1],
        pixels[off + width],
        pixels[off + width + 1],
    ];
    if a == b && a == c && a == d {
        return a;
    }
    let dx = ((x - ix as f32) * 256.) as u32;
    let dy = ((y - iy as f32) * 256.) as u32;
    std::array::from_fn(|i| {
        let top = a[i] as u32 * (256 - dx) + b[i] as u32 * dx;
        let bottom = c[i] as u32 * (256 - dx) + d[i] as u32 * dx;
        ((top * (256 - dy) + bottom * dy + 32768) >> 16) as u8
    })
}

fn shade(mut pixel: Pixel, light: f32) -> Pixel {
    let scale = 1. - light.abs();
    let offset = light.max(0.) * 255.;
    for c in &mut pixel[..3] {
        *c = (*c as f32 * scale + offset).round() as u8;
    }
    pixel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilted_text_interpolates_between_pixel_centers_without_wrapping() {
        let grid = [
            [0, 0, 0, 255],
            [64, 64, 64, 255],
            [128, 128, 128, 255],
            [192, 192, 192, 255],
        ];
        assert_eq!(sample(&grid, 2, 2, 0.5, 0.5), grid[0]);
        assert_eq!(sample(&grid, 2, 2, 1., 1.), [96, 96, 96, 255]);
        assert_eq!(sample(&grid, 2, 2, 1.9, 1.9), grid[3]);
    }

    #[test]
    fn curl_keeps_both_endpoints_and_never_changes_frame_size() {
        assert!(Sheets::new(0, &[], &[], false).is_none());
        assert!(Sheets::new(20, &[0; 80], &[0; 81], false).is_none());
        for (w, h) in [(2, 1), (9, 25), (320, 13), (501, 307)] {
            for spread in [false, true] {
                let a = [41, 47, 60, 255].repeat(w * h);
                let b = [253, 238, 210, 255].repeat(w * h);
                let pages = Sheets::new(w, &a, &b, spread).unwrap();
                for realistic in [false, true] {
                    assert_eq!(pages.frame(-0.1, realistic, 1.), a);
                    assert_eq!(pages.frame(1.1, realistic, -1.), b);
                    for t in [0.001, 0.25, 0.5, 0.9, 0.999] {
                        let pixels = pages.frame(t, realistic, if t < 0.5 { -1. } else { 1. });
                        assert_eq!(pixels.len(), a.len());
                        assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
                    }
                }
            }
        }
    }

    #[test]
    fn spread_keeps_stationary_pages_on_opposite_sides_of_the_spine() {
        let first = [30, 40, 50, 255].repeat(200);
        let second = [70, 80, 90, 255].repeat(200);
        let sheets = Sheets::new(200, &first, &second, true).unwrap();
        let frame = sheets.frame(0.5, true, 0.);
        assert_eq!(frame[..160], first[..160]);
        assert_eq!(frame[720..], second[720..]);
        assert_ne!(frame, sheets.frame(0.5, false, 0.));
    }
}
