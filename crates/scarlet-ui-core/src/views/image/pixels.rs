//! Operations on straight-alpha pixels in the form 0xAARRGGBB.

use crate::buffer::Buffer;
use crate::color::Color;
use alloc::vec::Vec;

/// The coverage of `pixels` in one color. The alpha of the color is left out.
pub(super) fn recolored(pixels: &[u32], tint: Color) -> Vec<u32> {
    let color = tint.to_bgra() & 0xff_ffff;
    pixels
        .iter()
        .map(|pixel| (pixel & 0xff00_0000) | color)
        .collect()
}

/// Give invisible pixels the color of the visible ones next to them.
///
/// Samplers mix the colors of neighbors without regard to their alpha. The
/// black that files have behind transparent pixels would darken every edge.
pub(super) fn color_edges(pixels: &mut [u32], width: usize) {
    let height = pixels.len() / width.max(1);
    let mut colored = Vec::new();
    // Whether there is anything visible in a column of the rows around `y`.
    let mut visible = alloc::vec![0u32; width];
    for y in 0..height {
        visible.fill(0);
        for row in
            pixels[y.saturating_sub(1) * width..(y + 2).min(height) * width].chunks_exact(width)
        {
            for (visible, pixel) in visible.iter_mut().zip(row) {
                *visible |= pixel >> 24;
            }
        }
        // Most pixels are not at an edge. Leave them out quickly.
        let (mut before, mut here) = (0, visible.first().copied().unwrap_or(0));
        for x in 0..width {
            let after = visible.get(x + 1).copied().unwrap_or(0);
            let near = before | here | after;
            (before, here) = (here, after);
            if near == 0 || pixels[y * width + x] >> 24 != 0 {
                continue;
            }
            let (mut sum, mut count) = ([0u32; 3], 0);
            for near_y in y.saturating_sub(1)..(y + 2).min(height) {
                let row = near_y * width;
                for near in &pixels[row + x.saturating_sub(1)..row + (x + 2).min(width)] {
                    let [alpha, color @ ..] = near.to_be_bytes();
                    if alpha != 0 {
                        for (sum, value) in sum.iter_mut().zip(color) {
                            *sum += u32::from(value);
                        }
                        count += 1;
                    }
                }
            }
            let [red, green, blue] = sum.map(|sum| (sum / count) as u8);
            colored.push((y * width + x, u32::from_be_bytes([0, red, green, blue])));
        }
    }
    for (index, color) in colored {
        pixels[index] = color;
    }
}

/// Half as many pixels along each side, each the average of those it covers.
pub(super) fn halved(source: &Buffer) -> Buffer {
    let (width, height) = (source.width() as usize, source.height() as usize);
    let (half_width, half_height) = ((width / 2).max(1), (height / 2).max(1));
    let pixels = source.as_slice();
    let mut halved = Vec::with_capacity(half_width * half_height);
    for y in 0..half_height {
        // Three rows or columns now and then if their number is odd.
        let rows = y * height / half_height..(y + 1) * height / half_height;
        for x in 0..half_width {
            let columns = x * width / half_width..(x + 1) * width / half_width;
            let (mut sum, mut total, mut count) = ([0u32; 3], 0, 0);
            for row in rows.clone() {
                for pixel in &pixels[row * width + columns.start..row * width + columns.end] {
                    let alpha = pixel >> 24;
                    // Invisible pixels only count where there are no others.
                    let weight = alpha * 256 + u32::from(alpha == 0);
                    sum[0] += (pixel >> 16 & 0xff) * weight;
                    sum[1] += (pixel >> 8 & 0xff) * weight;
                    sum[2] += (pixel & 0xff) * weight;
                    total += weight;
                    count += 1;
                }
            }
            // At most nine of the 256 parts of a step are for invisible pixels.
            let alpha = (total / 256 + count / 2) / count;
            let [red, green, blue] = sum.map(|sum| (sum + total / 2) / total);
            halved.push(alpha << 24 | red << 16 | green << 8 | blue);
        }
    }
    Buffer::from_pixel_data(halved, half_width as u32, half_height as u32)
}
