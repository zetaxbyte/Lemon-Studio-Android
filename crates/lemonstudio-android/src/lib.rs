// SPDX-License-Identifier: GPL-3.0-or-later
//! NativeActivity entry point. Shares the desktop application's UI, session and DSP.

#![cfg(target_os = "android")]

mod audio;
mod fullscreen;
mod frame;
mod frame_clock;
mod gpu;
mod input;
mod pixels;
mod presenter;
mod render_size;
mod editors;

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use os_app::app::App;
use os_ui::Canvas;
use frame_clock::FrameClock;
use pixels::Region;
use presenter::Presenter;
use editors::AndroidFrames;
use os_plugkit::gui::{Button, keysym};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::android::{EventLoopBuilderExtAndroid, activity::AndroidApp};
use winit::window::{Window, WindowId};

// Use the same complete key translation as the desktop application.
#[path = "../../lemonstudio/src/winit_keys.rs"]
#[allow(dead_code)]
mod winit_keys;

static PROXY: OnceLock<Mutex<EventLoopProxy<()>>> = OnceLock::new();

struct AndroidLog;

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(
        priority: std::ffi::c_int,
        tag: *const std::ffi::c_char,
        text: *const std::ffi::c_char,
    ) -> std::ffi::c_int;
}

impl log::Log for AndroidLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let priority = match record.level() {
            log::Level::Error => 6,
            log::Level::Warn => 5,
            _ => 4,
        };
        let text =
            std::ffi::CString::new(format!("{}: {}", record.target(), record.args()).replace('\0', "\\0")).unwrap();
        // SAFETY: both strings are NUL terminated and remain alive for this synchronous NDK call.
        unsafe {
            __android_log_write(priority, c"LemonStudio".as_ptr(), text.as_ptr());
        }
    }

    fn flush(&self) {}
}

fn wake() {
    if let Some(proxy) = PROXY.get().and_then(|p| p.lock().ok()) {
        let _ = proxy.send_event(());
    }
}

#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    let _ = log::set_logger(&AndroidLog);
    log::set_max_level(log::LevelFilter::Info);
    if let Err(e) = run(android) {
        log::error!("{e}");
    }
}

fn run(android: AndroidApp) -> Result<(), Box<dyn std::error::Error>> {
    let internal = android.internal_data_path().ok_or("Android did not provide a private files directory")?;
    let documents = android.external_data_path().unwrap_or_else(|| internal.clone());
    for folder in ["Projects", "Samples", "Exports"] {
        std::fs::create_dir_all(documents.join(folder))?;
    }
    os_paths::init_android(internal, documents.clone());
    if let Some(settings) = os_paths::user_dir() {
        std::fs::create_dir_all(settings)?;
    }
    lemon_android_plugins::install()?;
    os_app::panic_log::install();
    os_app::mix_threads::start(&os_app::settings_file::store());
    let event_loop = EventLoop::builder().with_android_app(android.clone()).build()?;
    // An Activity can be recreated within the same process.
    if let Some(proxy) = PROXY.get() {
        *proxy.lock().unwrap_or_else(|p| p.into_inner()) = event_loop.create_proxy();
    } else {
        let _ = PROXY.set(Mutex::new(event_loop.create_proxy()));
    }
    os_app::set_waker(wake);
    os_clap::set_waker(wake);
    os_clap::set_main_thread();
    os_hostlink::set_host_waker(wake);
    os_plugkit::gui::init(wake, documents);
    let recovery = os_paths::user_file("android-recovery.lemon").filter(|p| p.is_file());
    let restored = recovery.is_some();
    let mut app = App::new(None);
    let editors = AndroidFrames::new();
    app.state.editor_host.frames = Box::new(editors.clone());
    // In-process editor tokens are nonzero; this also enables the host's own plugin/preset popups.
    app.state.session.plugins.owner = 1;
    // Register the vendor factories and rebuild picker/browser/manager lists before opening a project.
    app.start_plugins();
    let plugins = &app.state.session.plugins;
    log::info!("Android vendor plugins: {} instruments, {} effects", plugins.available.len(), plugins.effects.len());
    let missing: Vec<_> = lemon_android_plugins::PLUGINS
        .iter()
        .filter(|p| !plugins.available.iter().chain(&plugins.effects).any(|a| a.desc.id == p.id))
        .map(|p| p.name)
        .collect();
    if !missing.is_empty() {
        app.state.message = Some(format!("Bundled plugins unavailable: {}", missing.join(", ")));
        log::error!("Bundled plugins unavailable: {}", missing.join(", "));
    }
    if let Some(path) = recovery {
        app.open(path);
    }
    if restored {
        // A recovered copy must be saved explicitly to a project file.
        app.state.session.path = None;
        app.state.session.plugin_edited = true;
    } else {
        app.startup_project();
    }
    let mut shell = Shell {
        app,
        editors,
        window: None,
        surface: None,
        canvas: None,
        fingers: BTreeMap::new(),
        press: None,
        scrolling: false,
        pending_move: None,
        pending_scroll: (0.0, 0.0),
        dirty: true,
        clock: FrameClock::new(),
        android,
        keyboard: false,
    };
    event_loop.run_app(&mut shell)?;
    Ok(())
}

struct Press {
    id: u64,
    origin: (f32, f32),
    at: Instant,
    dragging: bool,
    consumed: bool,
}

struct Shell {
    app: App,
    editors: AndroidFrames,
    window: Option<Rc<Window>>,
    surface: Option<Presenter>,
    canvas: Option<Canvas>,
    fingers: BTreeMap<u64, (f32, f32)>,
    press: Option<Press>,
    scrolling: bool,
    pending_move: Option<(f32, f32)>,
    pending_scroll: (f32, f32),
    dirty: bool,
    clock: FrameClock,
    android: AndroidApp,
    keyboard: bool,
}

impl Shell {
    fn scale(&self) -> f32 {
        let Some(w) = &self.window else { return 1.0 };
        let size = w.inner_size();
        // Keep the complete workspace reachable on phones as well as tablets.
        (size.width as f32 / 1024.0).min(size.height as f32 / 600.0).min(w.scale_factor() as f32).max(0.25)
    }

    fn release_touch(&mut self) {
        self.flush_input();
        if self.press.as_ref().is_some_and(|p| p.dragging) {
            self.pointer_up(Button::Left);
        }
        self.press = None;
        self.fingers.clear();
        self.scrolling = false;
        self.app.typing_release_all();
    }

    fn move_pointer(&mut self, at: (f32, f32)) {
        if self.editors.motion(self.editor_at(at), at) {
            self.app.mouse = at;
            self.dirty = true;
            return;
        }
        if input::coalesce(self.app.drag.as_ref()) {
            self.pending_move = Some(at);
        } else {
            self.flush_input();
            self.app.mouse_move(at.0, at.1);
        }
    }

    fn flush_input(&mut self) {
        if let Some((x, y)) = self.pending_move.take() {
            self.app.mouse_move(x, y);
        }
        let (dx, dy) = std::mem::take(&mut self.pending_scroll);
        if dx != 0.0 || dy != 0.0 {
            self.pointer_wheel(dx, dy);
        }
    }

    fn editor_at(&self, at: (f32, f32)) -> Option<u32> {
        let os_app::app::Win::Hosted(row) = self.app.top_hit(at.0, at.1)?.win? else { return None };
        let window = self.app.state.editor_host.editors.get(&row)?.window.as_ref()?;
        Some(window.hwnd() as u32)
    }

    fn pointer_down(&mut self, button: Button) {
        if self.editors.down(self.editor_at(self.app.mouse), self.app.mouse, button) {
            self.dirty = true;
            return;
        }
        match button {
            Button::Left => self.app.mouse_down(),
            Button::Right => self.app.mouse_down_right(),
            Button::Middle => self.app.mouse_down_middle(),
        }
    }

    fn pointer_up(&mut self, button: Button) {
        if !self.editors.up(self.app.mouse, button) {
            self.app.mouse_up();
        }
        self.dirty = true;
    }

    fn pointer_wheel(&mut self, dx: f32, dy: f32) {
        if !self.editors.wheel(self.editor_at(self.app.mouse), self.app.mouse, dy) {
            self.app.wheel(dx, dy, self.app.shift, self.app.ctrl);
        }
        self.dirty = true;
    }

    fn checkpoint(&mut self) {
        if self.app.unsaved() {
            if let Some(path) = os_paths::user_file("android-recovery.lemon") {
                if let Some(Err(e)) = self.app.save_copy(path) {
                    log::error!("Could not save recovery project: {e}");
                }
            }
        } else if let Some(path) = os_paths::user_file("android-recovery.lemon") {
            let _ = std::fs::remove_file(path);
        }
    }

    fn touch(&mut self, touch: Touch) {
        let scale = self.scale();
        let at = (touch.location.x as f32 / scale, touch.location.y as f32 / scale);
        match touch.phase {
            TouchPhase::Started => {
                self.flush_input();
                self.fingers.insert(touch.id, at);
                if self.fingers.len() == 1 {
                    self.app.mouse_move(at.0, at.1);
                    let editor = self.editor_at(at).is_some();
                    if editor {
                        self.pointer_down(Button::Left);
                    }
                    self.press =
                        Some(Press { id: touch.id, origin: at, at: Instant::now(), dragging: editor, consumed: false });
                } else {
                    if self.press.as_ref().is_some_and(|p| p.dragging) {
                        self.pointer_up(Button::Left);
                    }
                    self.press = None;
                    self.scrolling = true;
                }
            }
            TouchPhase::Moved => {
                if let Some(old) = self.fingers.insert(touch.id, at) {
                    if self.scrolling {
                        self.pending_scroll.0 += (at.0 - old.0) / 40.0;
                        self.pending_scroll.1 += (at.1 - old.1) / 40.0;
                    } else if let Some(mut press) = self.press.take() {
                        if press.id == touch.id && !press.consumed {
                            if !press.dragging && (at.0 - press.origin.0).hypot(at.1 - press.origin.1) > 8.0 {
                                // Start on the pressed control, not on the position of the previous move.
                                self.app.mouse_move(press.origin.0, press.origin.1);
                                self.pointer_down(Button::Left);
                                press.dragging = true;
                            }
                            if press.dragging {
                                self.move_pointer(at);
                            }
                        }
                        self.press = Some(press);
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.flush_input();
                if let Some(press) = self.press.take() {
                    if press.id == touch.id {
                        if press.dragging {
                            if touch.phase == TouchPhase::Ended {
                                self.move_pointer(at);
                            }
                            self.pointer_up(Button::Left);
                        } else if !press.consumed && touch.phase == TouchPhase::Ended {
                            self.app.mouse_move(at.0, at.1);
                            self.pointer_down(Button::Left);
                            self.pointer_up(Button::Left);
                        }
                    } else {
                        self.press = Some(press);
                    }
                }
                self.fingers.remove(&touch.id);
                if self.fingers.is_empty() {
                    self.scrolling = false;
                }
            }
        }
        self.dirty = true;
    }

    fn redraw(&mut self, force_present: bool) -> Result<(), Box<dyn std::error::Error>> {
        let Some(window) = self.window.as_ref() else { return Ok(()) };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let accelerated = self.surface.as_ref().is_some_and(Presenter::accelerated);
        let (width, height, raster_scale) = render_size::canvas_size(size.width, size.height, accelerated);
        let scale = self.scale() * raster_scale;
        self.app.state.display_scale = window.scale_factor() as f32 * raster_scale;
        let mut resized = false;
        let canvas = match self.canvas.as_mut() {
            Some(canvas) => {
                if canvas.pixmap.width() != width || canvas.pixmap.height() != height || canvas.scale != scale {
                    canvas.resize(width, height, scale);
                    resized = true;
                }
                canvas
            }
            None => {
                resized = true;
                self.canvas.insert(Canvas::new(width, height, scale)?)
            }
        };
        if resized {
            log::info!("Canvas {width}x{height}, display {}x{}, GPU: {accelerated}", size.width, size.height);
            self.app.invalidate();
        }
        let damage = self.app.take_damage();
        if damage.is_none() && !force_present {
            self.dirty = self.app.has_damage();
            return Ok(());
        }
        if let Some(regions) = &damage {
            self.app.paint_region(canvas, regions.as_deref());
        }
        let moved = self.app.take_moved();
        let upload = match &damage {
            Some(Some(regions)) => regions
                .iter()
                .copied()
                .chain(moved.iter().map(|m| m.area))
                .filter_map(|region| {
                    let (x, y, width, height) = canvas.device_rect(region);
                    Region::from_xywh(x, y, width, height)
                })
                .reduce(Region::union),
            _ => None,
        };
        if let Some(surface) = self.surface.as_mut() {
            surface.present(canvas, upload, (size.width, size.height))?;
        }
        self.dirty = self.app.has_damage();
        Ok(())
    }
}

impl ApplicationHandler for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        fullscreen::apply(&self.android);
        audio::resume(&self.android);
        self.clock.resume();
        if self.window.is_some() {
            return;
        }
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let window = Rc::new(event_loop.create_window(Window::default_attributes().with_title("Lemon Studio"))?);
            let native = self.android.native_window().ok_or("Android did not provide a drawing surface")?;
            self.surface = Some(Presenter::new(native));
            self.window = Some(window);
            self.app.state.session.transport.open_device();
            self.app.auto_close.main_focused = true;
            self.dirty = true;
            self.app.invalidate();
            Ok(())
        })();
        if let Err(e) = result {
            log::error!("Could not resume: {e}");
            event_loop.exit();
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        audio::suspend(&self.android);
        self.clock.pause();
        self.release_touch();
        let keys = self.app.state.editor_host.open_keys();
        for key in keys {
            let state = &mut self.app.state;
            state.editor_host.close_if_open(&mut state.session.plugins, key);
        }
        self.checkpoint();
        self.app.state.session.transport.stop();
        self.app.state.session.transport.close_device();
        // Android invalidates the ANativeWindow on suspension. Drop graphics before returning.
        self.surface = None;
        self.window = None;
        self.canvas = None;
        self.android.hide_soft_input(false);
        self.keyboard = false;
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        audio::suspend(&self.android);
        os_app::layout::save(&self.app.state);
        if self.app.want_exit {
            if let Some(path) = os_paths::user_file("android-recovery.lemon") {
                let _ = std::fs::remove_file(path);
            }
        } else {
            self.checkpoint();
        }
    }

    // Wakes may come from vsync or workers. App::tick determines whether anything actually changed.
    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {}

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw(true) {
                    log::error!("Could not draw: {e}");
                    self.app.invalidate();
                    self.dirty = true;
                }
                return;
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.app.invalidate(),
            WindowEvent::CloseRequested => self.app.close_requested(),
            WindowEvent::Focused(on) => {
                self.app.auto_close.main_focused = on;
                self.app.main_focused(on);
                if on {
                    fullscreen::apply(&self.android);
                    audio::resume(&self.android);
                } else {
                    self.release_touch();
                    self.checkpoint();
                }
            }
            WindowEvent::Touch(touch) => self.touch(touch),
            WindowEvent::CursorMoved { position, .. } => {
                let k = self.scale();
                self.move_pointer((position.x as f32 / k, position.y as f32 / k));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.flush_input();
                match (state, button) {
                    (ElementState::Pressed, MouseButton::Left) => self.pointer_down(Button::Left),
                    (ElementState::Pressed, MouseButton::Right) => self.pointer_down(Button::Right),
                    (ElementState::Pressed, MouseButton::Middle) => self.pointer_down(Button::Middle),
                    (ElementState::Released, MouseButton::Right) => self.pointer_up(Button::Right),
                    (ElementState::Released, MouseButton::Middle) => self.pointer_up(Button::Middle),
                    (ElementState::Released, _) => self.pointer_up(Button::Left),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.flush_input();
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y),
                    MouseScrollDelta::PixelDelta(p) => {
                        (p.x as f32 / self.scale() / 40.0, p.y as f32 / self.scale() / 40.0)
                    }
                };
                self.pointer_wheel(dx, dy);
            }
            WindowEvent::ModifiersChanged(m) => {
                self.flush_input();
                self.app.ctrl = m.state().control_key();
                self.app.shift = m.state().shift_key();
                self.app.alt = m.state().alt_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.flush_input();
                let pressed = event.state == ElementState::Pressed;
                if pressed && self.editors.wants_keyboard() {
                    use winit::keyboard::{Key, NamedKey};
                    let (sym, text) = match &event.logical_key {
                        Key::Named(NamedKey::Enter) => (keysym::RETURN, None),
                        Key::Named(NamedKey::Backspace) => (keysym::BACKSPACE, None),
                        Key::Named(NamedKey::Escape | NamedKey::GoBack | NamedKey::BrowserBack) => {
                            (keysym::ESCAPE, None)
                        }
                        Key::Character(text) => (0, text.chars().next()),
                        _ => (0, None),
                    };
                    self.editors.key(sym, text);
                    self.dirty = true;
                    return;
                }
                if let winit::keyboard::PhysicalKey::Code(code) = event.physical_key {
                    if self.app.typing_key(winit_keys::code(code), pressed, self.app.ctrl, self.app.alt) {
                        return;
                    }
                    self.app.code = Some(winit_keys::code(code));
                }
                if pressed {
                    self.app.repeat = event.repeat;
                    let key = if matches!(
                        event.logical_key,
                        winit::keyboard::Key::Named(
                            winit::keyboard::NamedKey::GoBack | winit::keyboard::NamedKey::BrowserBack
                        )
                    ) {
                        os_app::keys::Key::Named(os_app::keys::NamedKey::Escape)
                    } else {
                        winit_keys::key(&event.logical_key)
                    };
                    self.app.key(&key, self.app.ctrl, self.app.alt);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.flush_input();
                for ch in text.chars() {
                    if self.editors.wants_keyboard() {
                        self.editors.key(0, Some(ch));
                    } else {
                        self.app.key(&os_app::keys::Key::Character(ch.to_string()), false, false);
                    }
                }
            }
            _ => {}
        }
        self.dirty = true;
        if self.app.want_exit {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        self.clock.request();
        if !self.clock.due(Instant::now()) {
            event_loop.set_control_flow(self.clock.control_flow());
            return;
        }
        self.flush_input();
        if let Some(mut p) = self.press.take() {
            let held_knob = self.editors.locked_capture()
                && self.fingers.get(&p.id).is_some_and(|at| (at.0 - p.origin.0).hypot(at.1 - p.origin.1) <= 8.0);
            if (!p.dragging || held_knob) && !p.consumed && p.at.elapsed() >= Duration::from_millis(550) {
                if held_knob {
                    self.pointer_up(Button::Left);
                }
                self.app.mouse_move(p.origin.0, p.origin.1);
                self.pointer_down(Button::Right);
                self.pointer_up(Button::Right);
                p.dragging = false;
                p.consumed = true;
                self.dirty = true;
            }
            self.press = Some(p);
        }
        self.dirty |= self.app.tick();
        for rect in self.editors.poll(self.app.state.work_rect()) {
            self.app.damage_rect(rect);
        }
        // Android has one native surface: keep tool windows inside that workspace.
        let detached: Vec<_> = self.app.state.detached.iter().map(|(win, _)| *win).collect();
        for win in detached {
            self.app.set_detached(win, false);
        }
        self.app.want_drag_window = false;
        self.app.want_maximize = false;
        self.app.want_minimize = false;
        if self.app.want_close {
            self.app.want_close = false;
            self.app.close_requested();
        }
        let text_dialog =
            self.app.state.dialogs.last().is_some_and(|d| !matches!(d.body, os_app::dialog::Body::Msg(_)));
        let keyboard = self.editors.wants_keyboard()
            || text_dialog
            || self.app.info_editing()
            || self.app.folder_cell_editing()
            || self.app.name_editing()
            || self.app.state.browser_search_focus
            || os_app::typein_ui::is_open(&self.app.state);
        if keyboard != self.keyboard {
            if keyboard {
                self.android.show_soft_input(false);
            } else {
                self.android.hide_soft_input(false);
                fullscreen::apply(&self.android);
            }
            self.keyboard = keyboard;
        }
        if self.app.want_exit {
            event_loop.exit();
            return;
        }
        if self.dirty || self.app.has_damage() {
            // We are already on the vsync callback's iteration. Paint here instead of adding another event-loop
            // turn with request_redraw; no-damage input frames skip texture upload/presentation altogether.
            if let Err(e) = self.redraw(false) {
                log::error!("Could not draw: {e}");
                self.app.invalidate();
                self.dirty = true;
            }
        }
        self.clock.request();
        event_loop.set_control_flow(self.clock.control_flow());
    }
}
