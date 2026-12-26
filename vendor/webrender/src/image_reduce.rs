/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

//! Images shown smaller than they are.
//!
//! A texture is read with the four texels around each point, so an image shown at a
//! third of its size skips most of its pixels and its edges come out jagged. Firefox
//! reduces such an image while decoding it (Lanczos, three lobes); here the reduced
//! copy is made when the image is uploaded, at the size it is shown at.

use api::units::DeviceIntSize;
use api::ImageDescriptor;

/// The side of the copy for an image side of `full` pixels shown on `shown` pixels.
/// An image at rest covers whole pixels and gets a copy of that very size; one that
/// is being zoomed changes size at every frame, and moves on by steps instead.
pub fn reduced_side(shown: f32, full: i32) -> i32 {
    let whole = shown.round();
    let side = if (shown - whole).abs() < 0.05 {
        whole
    } else {
        let step = (shown / 16.0).floor().max(1.0);
        (shown / step).ceil() * step
    };
    (side as i32).clamp(1, full)
}

/// For each pixel of the reduced side, the first pixel it comes from and how much
/// that one and the following ones count.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    const LOBES: f32 = 3.0;
    let sinc = |x: f32| {
        let x = x * std::f32::consts::PI;
        if x.abs() < 1e-4 { 1.0 } else { x.sin() / x }
    };
    let scale = from as f32 / to as f32;
    (0 .. to).map(|pixel| {
        let centre = (pixel as f32 + 0.5) * scale;
        let first = (centre - LOBES * scale).floor().max(0.0) as usize;
        let last = ((centre + LOBES * scale).ceil() as usize).min(from);
        let mut weights: Vec<f32> = (first .. last).map(|source| {
            let distance = (source as f32 + 0.5 - centre) / scale;
            if distance.abs() < LOBES { sinc(distance) * sinc(distance / LOBES) } else { 0.0 }
        }).collect();
        let sum: f32 = weights.iter().sum();
        weights.iter_mut().for_each(|weight| *weight /= sum);
        (first, weights)
    }).collect()
}

/// The image of `descriptor`, four bytes a pixel with the colours multiplied by the
/// alpha in the last one, reduced to `size`.
pub fn reduce(data: &[u8], descriptor: &ImageDescriptor, size: DeviceIntSize) -> Option<Vec<u8>> {
    let (width, height) = (descriptor.size.width as usize, descriptor.size.height as usize);
    let stride = descriptor.compute_stride() as usize;
    let data = data.get(descriptor.offset as usize ..)?;
    if width == 0 || height == 0 || data.len() < stride * (height - 1) + width * 4 {
        return None;
    }

    let columns = weights(width, size.width as usize);
    let mut lines = vec![[0.0f32; 4]; columns.len() * height];
    for (line, source) in lines.chunks_exact_mut(columns.len()).zip(data.chunks(stride)) {
        for (pixel, (first, weights)) in line.iter_mut().zip(&columns) {
            for (weight, texel) in weights.iter().zip(source[first * 4 ..].chunks_exact(4)) {
                for (sum, channel) in pixel.iter_mut().zip(texel) {
                    *sum += weight * *channel as f32;
                }
            }
        }
    }

    let mut reduced = Vec::with_capacity(columns.len() * size.height as usize * 4);
    let mut row = vec![[0.0f32; 4]; columns.len()];
    for (first, weights) in weights(height, size.height as usize) {
        row.fill([0.0; 4]);
        for (weight, line) in weights.iter().zip(lines[first * columns.len() ..].chunks_exact(columns.len())) {
            for (sums, pixel) in row.iter_mut().zip(line) {
                for (sum, channel) in sums.iter_mut().zip(pixel) {
                    *sum += weight * channel;
                }
            }
        }
        for [a, b, c, alpha] in &row {
            let alpha = alpha.round().clamp(0.0, 255.0);
            reduced.extend([a, b, c].map(|channel| channel.round().clamp(0.0, alpha) as u8));
            reduced.push(alpha as u8);
        }
    }
    Some(reduced)
}
