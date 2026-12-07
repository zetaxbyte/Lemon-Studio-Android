// SPDX-License-Identifier: GPL-3.0-or-later
//! Copy existing RGBA canvas pixels to a padded native buffer without allocating or swapping channels.

use std::io;
use std::mem::MaybeUninit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Region {
    pub fn from_xywh(x: usize, y: usize, width: usize, height: usize) -> Option<Self> {
        let region = Self {
            left: x.try_into().ok()?,
            top: y.try_into().ok()?,
            right: x.checked_add(width)?.try_into().ok()?,
            bottom: y.checked_add(height)?.try_into().ok()?,
        };
        (region.left < region.right && region.top < region.bottom).then_some(region)
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn clipped(self, width: usize, height: usize) -> Option<Self> {
        let width = width.min(i32::MAX as usize) as i32;
        let height = height.min(i32::MAX as usize) as i32;
        let region = Self {
            left: self.left.clamp(0, width),
            top: self.top.clamp(0, height),
            right: self.right.clamp(0, width),
            bottom: self.bottom.clamp(0, height),
        };
        (region.left < region.right && region.top < region.bottom).then_some(region)
    }
}

pub fn copy_rgba(
    source: &[u8],
    width: usize,
    height: usize,
    destination: &mut [MaybeUninit<u8>],
    stride: usize,
    region: Region,
) -> io::Result<usize> {
    let byte_len = |stride: usize| stride.checked_mul(height).and_then(|pixels| pixels.checked_mul(4));
    if stride < width
        || byte_len(width) != Some(source.len())
        || byte_len(stride).is_none_or(|length| length > destination.len())
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid RGBA buffer dimensions or stride"));
    }
    let Some(region) = region.clipped(width, height) else { return Ok(0) };
    let (x0, y0, x1, y1) = (region.left as usize, region.top as usize, region.right as usize, region.bottom as usize);
    if stride == width && x0 == 0 && x1 == width {
        let start = y0 * width * 4;
        let end = y1 * width * 4;
        copy_bytes(&source[start..end], &mut destination[start..end]);
        return Ok(end - start);
    }
    let length = (x1 - x0) * 4;
    for y in y0..y1 {
        let start = (y * width + x0) * 4;
        let output = (y * stride + x0) * 4;
        copy_bytes(&source[start..start + length], &mut destination[output..output + length]);
    }
    Ok(length * (y1 - y0))
}

fn copy_bytes(source: &[u8], destination: &mut [MaybeUninit<u8>]) {
    debug_assert_eq!(source.len(), destination.len());
    // SAFETY: both slices cover the checked range and cannot alias through this safe API. Writing through a raw
    // pointer initializes native memory without ever reading its potentially uninitialized contents.
    unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), destination.as_mut_ptr().cast(), source.len()) };
}
