// SPDX-License-Identifier: GPL-3.0-or-later
//! GLES 2 presents the persistent CPU canvas without locking Android's software buffer queue.

use std::ffi::{c_char, c_void};
use std::io;
use std::ptr;

use ndk::native_window::NativeWindow;
use os_ui::Canvas;

use crate::pixels::Region;

type Handle = *mut c_void;
const NONE: i32 = 0x3038;
const TEXTURE: u32 = 0x0de1;
const RGBA: u32 = 0x1908;
const BYTE: u32 = 0x1401;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetDisplay(native: Handle) -> Handle;
    fn eglInitialize(display: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(display: Handle, attrs: *const i32, config: *mut Handle, size: i32, count: *mut i32) -> u32;
    fn eglGetConfigAttrib(display: Handle, config: Handle, attr: i32, value: *mut i32) -> u32;
    fn eglBindAPI(api: u32) -> u32;
    fn eglCreateContext(display: Handle, config: Handle, share: Handle, attrs: *const i32) -> Handle;
    fn eglCreateWindowSurface(display: Handle, config: Handle, window: Handle, attrs: *const i32) -> Handle;
    fn eglMakeCurrent(display: Handle, draw: Handle, read: Handle, context: Handle) -> u32;
    fn eglSwapInterval(display: Handle, interval: i32) -> u32;
    fn eglSwapBuffers(display: Handle, surface: Handle) -> u32;
    fn eglDestroySurface(display: Handle, surface: Handle) -> u32;
    fn eglDestroyContext(display: Handle, context: Handle) -> u32;
    fn eglTerminate(display: Handle) -> u32;
    fn eglGetError() -> i32;
}

#[link(name = "GLESv2")]
unsafe extern "C" {
    fn glCreateShader(kind: u32) -> u32;
    fn glShaderSource(shader: u32, count: i32, source: *const *const c_char, length: *const i32);
    fn glCompileShader(shader: u32);
    fn glGetShaderiv(shader: u32, param: u32, value: *mut i32);
    fn glDeleteShader(shader: u32);
    fn glCreateProgram() -> u32;
    fn glAttachShader(program: u32, shader: u32);
    fn glBindAttribLocation(program: u32, index: u32, name: *const c_char);
    fn glLinkProgram(program: u32);
    fn glGetProgramiv(program: u32, param: u32, value: *mut i32);
    fn glUseProgram(program: u32);
    fn glDeleteProgram(program: u32);
    fn glGetUniformLocation(program: u32, name: *const c_char) -> i32;
    fn glUniform1i(location: i32, value: i32);
    fn glGenTextures(count: i32, textures: *mut u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glTexParameteri(target: u32, param: u32, value: i32);
    fn glTexImage2D(
        target: u32,
        level: i32,
        internal: i32,
        width: i32,
        height: i32,
        border: i32,
        format: u32,
        kind: u32,
        data: *const c_void,
    );
    fn glTexSubImage2D(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: u32,
        kind: u32,
        data: *const c_void,
    );
    fn glGenBuffers(count: i32, buffers: *mut u32);
    fn glBindBuffer(target: u32, buffer: u32);
    fn glBufferData(target: u32, size: isize, data: *const c_void, usage: u32);
    fn glEnableVertexAttribArray(index: u32);
    fn glVertexAttribPointer(index: u32, size: i32, kind: u32, normalized: u8, stride: i32, offset: *const c_void);
    fn glViewport(x: i32, y: i32, width: i32, height: i32);
    fn glDrawArrays(mode: u32, first: i32, count: i32);
    fn glGetError() -> u32;
}

pub struct Gpu {
    // Keeps ANativeWindow alive until its EGL surface is destroyed.
    _window: NativeWindow,
    display: Handle,
    context: Handle,
    surface: Handle,
    program: u32,
    texture: u32,
    vertices: u32,
    size: (u32, u32),
}

fn egl_error(operation: &str) -> io::Error {
    // SAFETY: eglGetError is valid even when initialization failed.
    io::Error::other(format!("{operation}: EGL error {:#x}", unsafe { eglGetError() }))
}

fn checked(result: u32, operation: &str) -> io::Result<()> {
    if result != 0 { Ok(()) } else { Err(egl_error(operation)) }
}

impl Gpu {
    pub fn window(&self) -> NativeWindow {
        self._window.clone()
    }

    pub fn new(window: NativeWindow) -> io::Result<Self> {
        let mut gpu = Self {
            _window: window,
            display: ptr::null_mut(),
            context: ptr::null_mut(),
            surface: ptr::null_mut(),
            program: 0,
            texture: 0,
            vertices: 0,
            size: (0, 0),
        };
        // SAFETY: all calls run on the owning render thread. EGL handles are checked before use and Drop cleans
        // partially initialized state on every failure. Attribute arrays are terminated by EGL_NONE.
        unsafe {
            gpu.display = eglGetDisplay(ptr::null_mut());
            if gpu.display.is_null() {
                return Err(egl_error("eglGetDisplay"));
            }
            checked(eglInitialize(gpu.display, ptr::null_mut(), ptr::null_mut()), "eglInitialize")?;
            checked(eglBindAPI(0x30a0), "eglBindAPI")?; // EGL_OPENGL_ES_API
            let attrs = [
                0x3033, 4, // EGL_SURFACE_TYPE, EGL_WINDOW_BIT
                0x3040, 4, // EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT
                0x3024, 8, 0x3023, 8, 0x3022, 8, // RGB8
                0x3025, 0, 0x3026, 0, // no depth or stencil
                NONE,
            ];
            let (mut config, mut count) = (ptr::null_mut(), 0);
            checked(eglChooseConfig(gpu.display, attrs.as_ptr(), &mut config, 1, &mut count), "eglChooseConfig")?;
            if count == 0 || config.is_null() {
                return Err(io::Error::other("No GLES 2 window configuration"));
            }
            let mut format = 0;
            checked(eglGetConfigAttrib(gpu.display, config, 0x302e, &mut format), "EGL_NATIVE_VISUAL_ID")?;
            // Zero dimensions keep the surface at the actual window size; only the pixel format changes.
            gpu._window.set_buffers_geometry(
                0,
                0,
                Some(ndk::hardware_buffer_format::HardwareBufferFormat::from(format)),
            )?;
            gpu.context = eglCreateContext(gpu.display, config, ptr::null_mut(), [0x3098, 2, NONE].as_ptr());
            if gpu.context.is_null() {
                return Err(egl_error("eglCreateContext"));
            }
            gpu.surface = eglCreateWindowSurface(gpu.display, config, gpu._window.ptr().as_ptr().cast(), ptr::null());
            if gpu.surface.is_null() {
                return Err(egl_error("eglCreateWindowSurface"));
            }
            checked(eglMakeCurrent(gpu.display, gpu.surface, gpu.surface, gpu.context), "eglMakeCurrent")?;
            checked(eglSwapInterval(gpu.display, 1), "eglSwapInterval")?;
        }
        gpu.program = make_program()?;
        // SAFETY: a current GLES 2 context exists. The driver copies the vertex data during glBufferData.
        unsafe {
            glUseProgram(gpu.program);
            glUniform1i(glGetUniformLocation(gpu.program, c"u_image".as_ptr()), 0);
            glGenTextures(1, &mut gpu.texture);
            glBindTexture(TEXTURE, gpu.texture);
            glTexParameteri(TEXTURE, 0x2801, 0x2601); // minification: linear
            glTexParameteri(TEXTURE, 0x2800, 0x2601); // magnification: linear
            glTexParameteri(TEXTURE, 0x2802, 0x812f); // clamp S and T (supports non-power-of-two textures)
            glTexParameteri(TEXTURE, 0x2803, 0x812f);
            // Canvas row zero is the top: top vertices sample v=0 rather than flipping the image.
            let vertices: [f32; 16] = [-1., 1., 0., 0., -1., -1., 0., 1., 1., 1., 1., 0., 1., -1., 1., 1.];
            glGenBuffers(1, &mut gpu.vertices);
            glBindBuffer(0x8892, gpu.vertices); // GL_ARRAY_BUFFER
            glBufferData(0x8892, size_of_val(&vertices) as isize, vertices.as_ptr().cast(), 0x88e4);
            glEnableVertexAttribArray(0);
            glEnableVertexAttribArray(1);
            glVertexAttribPointer(0, 2, 0x1406, 0, 16, ptr::null());
            glVertexAttribPointer(1, 2, 0x1406, 0, 16, 8_usize as *const c_void);
        }
        gpu.check_gl()?;
        log::info!("GLES 2 display active; CPU canvas is scaled by the GPU");
        Ok(gpu)
    }

    pub fn present(&mut self, canvas: &Canvas, damage: Option<Region>, viewport: (u32, u32)) -> io::Result<()> {
        let (width, height) = (canvas.pixmap.width(), canvas.pixmap.height());
        let resized = self.size != (width, height);
        let full = Region::from_xywh(0, 0, width as usize, height as usize).unwrap();
        let region = if resized { full } else { damage.unwrap_or(full) };
        // SAFETY: the checked RGBA pixmap owns width*height*4 bytes and remains alive through the upload. GLES 2
        // lacks row-length pixel storage, so upload contiguous full-width rows without allocating a staging buffer.
        unsafe {
            glBindTexture(TEXTURE, self.texture);
            if resized {
                glTexImage2D(
                    TEXTURE,
                    0,
                    RGBA as i32,
                    width as i32,
                    height as i32,
                    0,
                    RGBA,
                    BYTE,
                    canvas.pixmap.data().as_ptr().cast(),
                );
                self.size = (width, height);
            } else if let Some(region) = region.clipped(width as usize, height as usize) {
                let offset = region.top as usize * width as usize * 4;
                glTexSubImage2D(
                    TEXTURE,
                    0,
                    0,
                    region.top,
                    width as i32,
                    region.bottom - region.top,
                    RGBA,
                    BYTE,
                    canvas.pixmap.data()[offset..].as_ptr().cast(),
                );
            }
            glViewport(0, 0, viewport.0 as i32, viewport.1 as i32);
            glDrawArrays(0x0005, 0, 4); // GL_TRIANGLE_STRIP, covers the complete native window
        }
        self.check_gl()?;
        // SAFETY: this surface and context are current on their owning thread.
        checked(unsafe { eglSwapBuffers(self.display, self.surface) }, "eglSwapBuffers")
    }

    fn check_gl(&self) -> io::Result<()> {
        // SAFETY: called only while this context is current.
        let error = unsafe { glGetError() };
        if error == 0 { Ok(()) } else { Err(io::Error::other(format!("GLES error {error:#x}"))) }
    }
}

fn make_program() -> io::Result<u32> {
    // SAFETY: called with a current GLES 2 context. Shader sources are NUL terminated and driver-owned after the
    // calls return. Shader objects are deleted on every path; the program retains linked shader code.
    unsafe {
        let program = glCreateProgram();
        for (kind, source) in [
            (0x8b31, c"attribute vec2 position; attribute vec2 uv; varying mediump vec2 texcoord; void main(){texcoord=uv;gl_Position=vec4(position,0.0,1.0);}"),
            (0x8b30, c"precision mediump float; varying mediump vec2 texcoord; uniform sampler2D u_image; void main(){gl_FragColor=vec4(texture2D(u_image,texcoord).rgb,1.0);}"),
        ] {
            let shader = glCreateShader(kind);
            glShaderSource(shader, 1, &source.as_ptr(), ptr::null());
            glCompileShader(shader);
            let mut compiled = 0;
            glGetShaderiv(shader, 0x8b81, &mut compiled);
            if compiled == 0 {
                glDeleteShader(shader);
                glDeleteProgram(program);
                return Err(io::Error::other("GLES display shader did not compile"));
            }
            glAttachShader(program, shader);
            glDeleteShader(shader);
        }
        glBindAttribLocation(program, 0, c"position".as_ptr());
        glBindAttribLocation(program, 1, c"uv".as_ptr());
        glLinkProgram(program);
        let mut linked = 0;
        glGetProgramiv(program, 0x8b82, &mut linked);
        if linked == 0 {
            glDeleteProgram(program);
            return Err(io::Error::other("GLES display program did not link"));
        }
        Ok(program)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: all EGL objects belong to this thread. Destroying the context releases all GL objects; the
        // NativeWindow is retained until after the surface is disconnected, allowing a software fallback on failure.
        unsafe {
            if !self.display.is_null() {
                eglMakeCurrent(self.display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
                if !self.surface.is_null() {
                    eglDestroySurface(self.display, self.surface);
                }
                if !self.context.is_null() {
                    eglDestroyContext(self.display, self.context);
                }
                eglTerminate(self.display);
            }
        }
    }
}
