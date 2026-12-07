// SPDX-License-Identifier: GPL-3.0-or-later
//! GPU presentation, with direct RGBA uploads to ANativeWindow as a compatibility fallback.

use std::io;

use ndk::hardware_buffer_format::HardwareBufferFormat;
use ndk::native_window::{NativeWindow, Rect};
use os_ui::Canvas;

use crate::gpu::Gpu;
use crate::pixels::{Region, copy_rgba};

pub enum Presenter {
    Gpu(Gpu),
    Software(Software),
}

impl Presenter {
    pub fn new(window: NativeWindow) -> Self {
        match Gpu::new(window.clone()) {
            Ok(gpu) => Self::Gpu(gpu),
            Err(error) => {
                log::warn!("GPU display unavailable, using native software buffer: {error}");
                Self::Software(Software { window, size: (0, 0) })
            }
        }
    }

    pub fn accelerated(&self) -> bool {
        matches!(self, Self::Gpu(_))
    }

    pub fn present(&mut self, canvas: &Canvas, damage: Option<Region>, viewport: (u32, u32)) -> io::Result<()> {
        let result = match self {
            Self::Gpu(gpu) => gpu.present(canvas, damage, viewport),
            Self::Software(software) => software.present(canvas, damage),
        };
        if result.is_err() {
            if let Self::Gpu(gpu) = self {
                let window = gpu.window();
                // Drop EGL before the next frame locks the native software buffer queue. The shell invalidates
                // after this error and rebuilds its canvas at full native resolution for the fallback.
                log::warn!("GPU presentation failed; switching to the native software buffer");
                *self = Self::Software(Software { window, size: (0, 0) });
            }
        }
        result
    }
}

pub struct Software {
    window: NativeWindow,
    size: (u32, u32),
}

impl Software {
    pub fn present(&mut self, canvas: &Canvas, damage: Option<Region>) -> io::Result<()> {
        let (width, height) = (canvas.pixmap.width(), canvas.pixmap.height());
        let resized = self.size != (width, height);
        if resized {
            let convert = |size: u32| i32::try_from(size).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e));
            self.window.set_buffers_geometry(
                convert(width)?,
                convert(height)?,
                Some(HardwareBufferFormat::R8G8B8X8_UNORM),
            )?;
            self.size = (width, height);
        }
        let full = Region::from_xywh(0, 0, width as usize, height as usize).unwrap();
        let requested = if resized { full } else { damage.unwrap_or(full) };
        let mut bounds =
            Rect { left: requested.left, top: requested.top, right: requested.right, bottom: requested.bottom };
        // Android preserves pixels outside this region and may expand it for a recycled buffer. Always copy the
        // returned area from the persistent canvas, including regions moved by the application's scroll blits.
        let mut buffer = self.window.lock(Some(&mut bounds))?;
        if buffer.width() != width as usize
            || buffer.height() != height as usize
            || !matches!(buffer.format(), HardwareBufferFormat::R8G8B8X8_UNORM | HardwareBufferFormat::R8G8B8A8_UNORM)
        {
            return Err(io::Error::other("Android returned an unexpected native buffer size or format"));
        }
        let stride = buffer.stride();
        let destination = buffer.bytes().ok_or_else(|| io::Error::other("Native buffer has no RGBA storage"))?;
        copy_rgba(
            canvas.pixmap.data(),
            width as usize,
            height as usize,
            destination,
            stride,
            Region { left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom },
        )?;
        // The lock guard unlocks and posts the buffer here. No intermediate full-screen allocation or swizzle.
        Ok(())
    }
}
