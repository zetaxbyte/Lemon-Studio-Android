// SPDX-License-Identifier: GPL-3.0-or-later
//! In-process editor surfaces. Each existing plugin GUI loop runs on its worker; the Android shell composites
//! its latest pixels and forwards input. The Unix CLAP parent field carries an opaque registry token, never X11.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use os_theme::Palette;
use os_ui::{Canvas, Color, Font};

pub use crate::input::{Button, Input, keysym, keysym_char};
use crate::MenuDef;

pub type Parent = u32;
pub type Slot = Arc<Mutex<Option<Waker>>>;

#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

struct State {
    queue: VecDeque<Input>,
    quit: bool,
    changed: bool,
    bitmap: Option<Arc<Bitmap>>,
    size: (u32, u32),
    origin: (i32, i32),
    text: bool,
    locked: bool,
}

pub struct Area {
    state: Mutex<State>,
    ready: Condvar,
}

static AREAS: OnceLock<Mutex<BTreeMap<Parent, Arc<Area>>>> = OnceLock::new();
static NEXT: AtomicU32 = AtomicU32::new(1);
static WAKE: OnceLock<fn()> = OnceLock::new();
static FILE_ROOT: OnceLock<PathBuf> = OnceLock::new();

fn areas() -> &'static Mutex<BTreeMap<Parent, Arc<Area>>> {
    AREAS.get_or_init(Default::default)
}

fn wake_host() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

pub fn init(wake: fn(), files: PathBuf) {
    let _ = WAKE.set(wake);
    let _ = FILE_ROOT.set(files);
}

pub fn create_area() -> (Parent, Arc<Area>) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let area = Arc::new(Area {
        state: Mutex::new(State {
            queue: VecDeque::new(),
            quit: false,
            changed: true,
            bitmap: None,
            size: (1, 1),
            origin: (0, 0),
            text: false,
            locked: false,
        }),
        ready: Condvar::new(),
    });
    areas().lock().unwrap().insert(id, area.clone());
    (id, area)
}

pub fn remove_area(id: Parent) {
    if let Some(area) = areas().lock().unwrap().remove(&id) {
        area.stop();
    }
}

impl Area {
    pub fn send(&self, input: Input) {
        let mut s = self.state.lock().unwrap();
        // Only held knob drags merge absolute motion. Drawing strokes and note gestures keep every point.
        if s.locked && matches!(input, Input::Move { .. }) && matches!(s.queue.back(), Some(Input::Move { .. })) {
            s.queue.pop_back();
        }
        s.queue.push_back(input);
        self.ready.notify_one();
    }

    pub fn bitmap(&self) -> Option<Arc<Bitmap>> {
        self.state.lock().unwrap().bitmap.clone()
    }

    pub fn take_changed(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap().changed)
    }

    pub fn wants_keyboard(&self) -> bool {
        self.state.lock().unwrap().text
    }

    pub fn locked(&self) -> bool {
        self.state.lock().unwrap().locked
    }

    pub fn set_origin(&self, origin: (i32, i32)) {
        self.state.lock().unwrap().origin = origin;
    }

    fn stop(&self) {
        self.state.lock().unwrap().quit = true;
        self.ready.notify_all();
    }
}

#[derive(Clone)]
pub struct Waker(Arc<Area>);

impl Waker {
    pub fn wake(&self) {
        let mut s = self.0.state.lock().unwrap();
        if !matches!(s.queue.back(), Some(Input::Tick)) {
            s.queue.push_back(Input::Tick);
        }
        self.0.ready.notify_one();
    }
}

pub fn notify(slot: &Slot) {
    if let Some(waker) = slot.lock().unwrap().as_ref() {
        waker.wake();
    }
}

pub struct EditorThread {
    area: Arc<Area>,
    slot: Slot,
    thread: Option<JoinHandle<()>>,
}

impl Drop for EditorThread {
    fn drop(&mut self) {
        *self.slot.lock().unwrap() = None;
        self.area.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn spawn(
    parent: Parent,
    size: (u32, u32),
    slot: &Slot,
    run: impl FnOnce(Window) + Send + 'static,
) -> Option<EditorThread> {
    let area = areas().lock().unwrap().get(&parent)?.clone();
    {
        let mut s = area.state.lock().unwrap();
        s.quit = false;
        s.size = size;
        s.queue.push_back(Input::Expose);
    }
    *slot.lock().unwrap() = Some(Waker(area.clone()));
    let window = Window {
        win: parent,
        area: area.clone(),
        locked: false,
        pointer: (0.0, 0.0),
        pressed: None,
        last_press: None,
        tick: Duration::from_millis(16),
        next_tick: Instant::now(),
    };
    let thread = std::thread::Builder::new().name("Android plugin editor".into()).spawn(move || run(window)).ok()?;
    Some(EditorThread { area, slot: slot.clone(), thread: Some(thread) })
}

pub struct Window {
    pub win: Parent,
    area: Arc<Area>,
    locked: bool,
    pointer: (f32, f32),
    pressed: Option<Button>,
    last_press: Option<(Instant, Button, (f32, f32))>,
    tick: Duration,
    next_tick: Instant,
}

impl Window {
    pub fn idle(&self) -> bool {
        self.area.state.lock().unwrap().queue.is_empty()
    }

    pub fn mods(&self) -> (bool, bool, bool) {
        (false, false, false)
    }
    pub fn locked(&self) -> bool {
        self.locked
    }
    pub fn lock(&mut self) {
        self.locked = true;
        self.area.state.lock().unwrap().locked = true;
    }
    pub fn unlock(&mut self) {
        self.locked = false;
        self.area.state.lock().unwrap().locked = false;
    }
    pub fn set_tick(&mut self, tick: Duration) {
        self.tick = tick.max(Duration::from_millis(8));
    }
    pub fn accept_files(&self) {}

    pub fn next(&mut self) -> Option<Input> {
        let mut s = self.area.state.lock().unwrap();
        loop {
            if s.quit {
                // Let the existing editor logic release its knob or preview key before the worker exits.
                if let Some(btn) = self.pressed.take() {
                    return Some(Input::Up { btn });
                }
                return None;
            }
            if let Some(event) = s.queue.pop_front() {
                return Some(match event {
                    Input::Move { x, y } => {
                        let (last_x, last_y) = std::mem::replace(&mut self.pointer, (x, y));
                        if self.locked { Input::Delta { dx: x - last_x, dy: y - last_y } } else { Input::Move { x, y } }
                    }
                    Input::Down { x, y, btn, .. } => {
                        self.pointer = (x, y);
                        self.pressed = Some(btn);
                        let dbl = self.last_press.is_some_and(|(time, previous, at)| {
                            btn == previous
                                && time.elapsed() < Duration::from_millis(400)
                                && (at.0 - x).hypot(at.1 - y) < 8.0
                        });
                        self.last_press = (!dbl).then_some((Instant::now(), btn, (x, y)));
                        Input::Down { x, y, btn, dbl }
                    }
                    Input::Up { btn } => {
                        self.pressed = None;
                        Input::Up { btn }
                    }
                    _ => event,
                });
            }
            let now = Instant::now();
            if now >= self.next_tick {
                self.next_tick = now + self.tick;
                return Some(Input::Tick);
            }
            let (state, _) = self.area.ready.wait_timeout(s, self.next_tick.saturating_duration_since(now)).unwrap();
            s = state;
        }
    }

    pub fn blit(&self, pixels: &[u32], width: u32, height: u32) {
        if pixels.len() < width as usize * height as usize {
            return;
        }
        let mut s = self.area.state.lock().unwrap();
        s.bitmap =
            Some(Arc::new(Bitmap { width, height, pixels: pixels[..width as usize * height as usize].to_vec() }));
        s.changed = true;
        drop(s);
        wake_host();
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.area.state.lock().unwrap().size = (width.max(1), height.max(1));
    }

    pub fn to_root(&self, x: i32, y: i32) -> (i32, i32) {
        let (ox, oy) = self.area.state.lock().unwrap().origin;
        (ox + x, oy + y)
    }

    fn show(&self, canvas: &Canvas) {
        let mut pixels = vec![0; canvas.pixmap.width() as usize * canvas.pixmap.height() as usize];
        canvas.copy_to_xrgb(&mut pixels);
        self.blit(&pixels, canvas.pixmap.width(), canvas.pixmap.height());
    }

    fn modal_canvas(&self) -> Option<Canvas> {
        let (w, h) = self.area.state.lock().unwrap().size;
        Canvas::new(w.max(1), h.max(1), 1.0).ok()
    }

    pub fn popup<C: Clone>(
        &mut self,
        _x: i32,
        _y: i32,
        def: &MenuDef<C>,
        _palette: &Palette,
        _scale: f32,
    ) -> Option<C> {
        self.unlock();
        self.popup_page(def)
    }

    fn popup_page<C: Clone>(&mut self, def: &MenuDef<C>) -> Option<C> {
        use os_ui::kit::menu::MenuItem;
        let mut canvas = self.modal_canvas()?;
        let mut scroll = 0_usize;
        loop {
            canvas.begin_frame(None);
            canvas.clear(Color::rgb(0x20282c));
            let (width, height) = canvas.size();
            canvas.text(Font::new(17), 10.0, 9.0, Color::rgb(0xa7f074), "Plugin menu");
            canvas.text(Font::new(16), width - 65.0, 9.0, Color::rgb(0xffffff), "Back");
            let shown = ((height - 40.0) / 28.0).max(1.0) as usize;
            for (row, item) in def.items.iter().skip(scroll).take(shown).enumerate() {
                let (label, enabled) = match item {
                    MenuItem::Item { label, enabled, .. } => (label.as_str(), *enabled),
                    MenuItem::Head(label) => (label.as_str(), false),
                    MenuItem::Sep | MenuItem::Column => ("────────", false),
                };
                canvas.text_clip(
                    Font::new(15),
                    12.0,
                    42.0 + row as f32 * 28.0,
                    width - 24.0,
                    Color::rgb(if enabled { 0xe1e8ea } else { 0x788488 }),
                    label,
                );
            }
            self.show(&canvas);
            match self.next()? {
                Input::Down { x, y, .. } if y < 36.0 && x > width - 80.0 => return None,
                Input::Down { y, btn: Button::Left, .. } if y >= 36.0 => {
                    let index = scroll + ((y - 36.0) / 28.0) as usize;
                    if let Some(sub) = def.sub(index) {
                        if let Some(pick) = self.popup_page(sub) {
                            return Some(pick);
                        }
                    } else if matches!(def.items.get(index), Some(MenuItem::Item { enabled: true, .. })) {
                        return def.cmds.get(index).cloned();
                    }
                }
                Input::Wheel { notches, .. } => {
                    scroll = (scroll as i32 - (notches * 3.0) as i32)
                        .clamp(0, def.items.len().saturating_sub(shown) as i32) as usize
                }
                Input::Key { sym: keysym::ESCAPE, .. } => return None,
                _ => {}
            }
        }
    }

    pub fn type_in(&mut self, _x: i32, _y: i32, text: &str, _scale: f32) -> Option<String> {
        self.unlock();
        self.area.state.lock().unwrap().text = true;
        wake_host();
        let result = self.text_box(text);
        self.area.state.lock().unwrap().text = false;
        wake_host();
        result
    }

    fn text_box(&mut self, text: &str) -> Option<String> {
        let mut canvas = self.modal_canvas()?;
        let mut value = text.to_string();
        let mut replace = true;
        loop {
            canvas.begin_frame(None);
            canvas.clear(Color::rgb(0x20282c));
            let (w, h) = canvas.size();
            canvas.text(Font::new(18), 12.0, 15.0, Color::rgb(0xa7f074), "Enter value");
            canvas.text_clip(Font::new(20), 12.0, 65.0, w - 24.0, Color::rgb(0xffffff), &value);
            canvas.text(Font::new(18), 12.0, h - 35.0, Color::rgb(0xffffff), "Cancel");
            canvas.text(Font::new(18), w - 90.0, h - 35.0, Color::rgb(0xa7f074), "Apply");
            self.show(&canvas);
            match self.next()? {
                Input::Key { sym: keysym::RETURN | keysym::KP_ENTER, .. } => return Some(value),
                Input::Key { sym: keysym::ESCAPE, .. } => return None,
                Input::Key { sym: keysym::BACKSPACE, .. } => {
                    if replace {
                        value.clear();
                    } else {
                        value.pop();
                    }
                    replace = false;
                }
                Input::Key { text: Some(c), .. } if !c.is_control() => {
                    if replace {
                        value.clear();
                        replace = false;
                    }
                    value.push(c);
                }
                Input::Down { x, y, .. } if y > h - 50.0 => return if x > w / 2.0 { Some(value) } else { None },
                _ => {}
            }
        }
    }

    pub fn dialog<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
        DIALOG_AREA.with(|slot| slot.set(self.win));
        let result = f();
        DIALOG_AREA.with(|slot| slot.set(0));
        Some(result)
    }
}

thread_local! { static DIALOG_AREA: Cell<Parent> = const { Cell::new(0) }; }

/// File pickers used by the shared editor loops, drawn inside the editor on Android.
pub mod rfd {
    use super::*;

    #[derive(Default)]
    pub struct FileDialog {
        title: String,
        name: String,
        extensions: Vec<String>,
    }

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn set_title(mut self, title: impl Into<String>) -> Self {
            self.title = title.into();
            self
        }
        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.name = name.into();
            self
        }
        pub fn add_filter(mut self, _label: &str, extensions: &[&str]) -> Self {
            self.extensions.extend(extensions.iter().map(|s| s.to_lowercase()));
            self
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            self.pick(false)
        }
        pub fn save_file(self) -> Option<PathBuf> {
            self.pick(true)
        }

        fn pick(self, save: bool) -> Option<PathBuf> {
            let id = DIALOG_AREA.with(Cell::get);
            let area = areas().lock().unwrap().get(&id)?.clone();
            let mut window = Window {
                win: id,
                area,
                locked: false,
                pointer: (0.0, 0.0),
                pressed: None,
                last_press: None,
                tick: Duration::from_millis(50),
                next_tick: Instant::now(),
            };
            let mut dir = FILE_ROOT.get()?.clone();
            let mut scroll = 0_usize;
            let mut canvas = window.modal_canvas()?;
            loop {
                let mut entries: Vec<_> = std::fs::read_dir(&dir)
                    .ok()?
                    .filter_map(Result::ok)
                    .filter(|e| {
                        e.path().is_dir()
                            || self.extensions.is_empty()
                            || e.path().extension().is_some_and(|ext| {
                                self.extensions.iter().any(|s| ext.to_string_lossy().to_lowercase() == *s)
                            })
                    })
                    .collect();
                entries.sort_by_key(|e| (!e.path().is_dir(), e.file_name().to_string_lossy().to_lowercase()));
                let (w, h) = canvas.size();
                let shown = ((h - 100.0) / 28.0).max(1.0) as usize;
                scroll = scroll.min(entries.len().saturating_sub(shown));
                canvas.begin_frame(None);
                canvas.clear(Color::rgb(0x20282c));
                canvas.text_clip(Font::new(18), 10.0, 9.0, w - 90.0, Color::rgb(0xa7f074), &self.title);
                canvas.text(Font::new(16), w - 65.0, 9.0, Color::rgb(0xffffff), "Cancel");
                canvas.text_clip(Font::new(13), 10.0, 38.0, w - 20.0, Color::rgb(0x98a8ae), &dir.to_string_lossy());
                canvas.text(Font::new(16), 12.0, 61.0, Color::rgb(0xffffff), ".. / Parent folder");
                for (i, entry) in entries.iter().skip(scroll).take(shown).enumerate() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let name = if entry.path().is_dir() { format!("[ {name} ]") } else { name };
                    canvas.text_clip(
                        Font::new(15),
                        12.0,
                        91.0 + i as f32 * 28.0,
                        w - 24.0,
                        Color::rgb(0xe1e8ea),
                        &name,
                    );
                }
                if save {
                    canvas.text(Font::new(16), 12.0, h - 26.0, Color::rgb(0xa7f074), "Save in this folder...");
                }
                window.show(&canvas);
                match window.next()? {
                    Input::Down { x, y, .. } if y < 35.0 && x > w - 85.0 => return None,
                    Input::Down { y, .. } if save && y > h - 36.0 => {
                        let initial = if self.name.is_empty() { "sample.wav" } else { &self.name };
                        let name = window.type_in(0, 0, initial, 1.0)?;
                        if name.is_empty() || name.contains('/') || name.contains('\\') {
                            continue;
                        }
                        let mut path = dir.join(name);
                        if path.extension().is_none() {
                            if let Some(ext) = self.extensions.first() {
                                path.set_extension(ext);
                            }
                        }
                        if path.exists() {
                            // Existing files require an explicit confirmation through the same value box.
                            if window.type_in(0, 0, "Type OVERWRITE to replace this file", 1.0)?.trim() != "OVERWRITE" {
                                continue;
                            }
                        }
                        return Some(path);
                    }
                    Input::Down { y, .. } if (55.0..85.0).contains(&y) => {
                        if let Some(parent) = dir.parent() {
                            dir = parent.to_owned();
                            scroll = 0;
                        }
                    }
                    Input::Down { y, .. } if y >= 85.0 => {
                        if let Some(entry) = entries.get(scroll + ((y - 85.0) / 28.0) as usize) {
                            if entry.path().is_dir() {
                                dir = entry.path();
                                scroll = 0;
                            } else if !save {
                                return Some(entry.path());
                            }
                        }
                    }
                    Input::Wheel { notches, .. } => {
                        scroll = (scroll as i32 - (notches * 3.0) as i32)
                            .clamp(0, entries.len().saturating_sub(shown) as i32)
                            as usize
                    }
                    Input::Key { sym: keysym::ESCAPE, .. } => return None,
                    _ => {}
                }
            }
        }
    }
}
