// SPDX-License-Identifier: GPL-3.0-or-later
//! Bound software rasterization cost while preserving the workspace and input coordinates.

pub fn canvas_size(width: u32, height: u32, accelerated: bool) -> (u32, u32, f32) {
    if width == 0 || height == 0 || !accelerated {
        return (width, height, 1.0);
    }
    // Keep the short edge at most 720 px and the long edge at most 1600 px. GLES scales to the full display;
    // a 2400x1080 phone paints 1600x720 (56% fewer pixels), a 3200x1440 phone paints 75% fewer pixels.
    let factor = (720.0 / width.min(height) as f32).min(1600.0 / width.max(height) as f32).min(1.0);
    let raster_width = (width as f32 * factor).round().max(1.0) as u32;
    let raster_height = (height as f32 * factor).round().max(1.0) as u32;
    (raster_width, raster_height, factor)
}
