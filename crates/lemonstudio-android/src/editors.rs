// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin frames composited into the workspace, with the original editor logic running through os-plugkit.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use os_app::plugin_window::{self as frame, ChannelInfo, Frame, FrameEvent, FrameWindow, Frames, Reply};
use os_hostlink::PageIcon;
use os_plugkit::gui::{self, Area, Bitmap, Button, Input};
use os_ui::{Canvas, Rect};

#[derive(Clone)]
pub struct AndroidFrames(Rc<RefCell<Workspace>>);

struct Workspace {
    frames: BTreeMap<u32, Weak<RefCell<Data>>>,
    work: Rect,
    capture: Option<(u32, Capture)>,
    focused: Option<u32>,
    damage: Vec<Rect>,
}

#[derive(Clone, Copy)]
enum Capture {
    Body,
    Chrome,
    Move { at: (f32, f32), origin: (f32, f32) },
}

struct Data {
    id: u32,
    area: Arc<Area>,
    state: frame::State,
    rect: Rect,
    fit: f32,
    dirty: bool,
    announced: bool,
    bitmap: Option<Arc<Bitmap>>,
    image: Vec<u32>,
    canvas: Option<Canvas>,
    workspace: Weak<RefCell<Workspace>>,
}

struct EmbeddedFrame(Rc<RefCell<Data>>);

impl AndroidFrames {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(Workspace {
            frames: BTreeMap::new(),
            work: Rect::new(0.0, 83.0, 1024.0, 517.0),
            capture: None,
            focused: None,
            damage: Vec::new(),
        })))
    }

    fn get(&self, id: u32) -> Option<Rc<RefCell<Data>>> {
        self.0.borrow().frames.get(&id)?.upgrade()
    }

    pub fn poll(&self, work: Rect) -> Vec<Rect> {
        let mut workspace = self.0.borrow_mut();
        workspace.work = work;
        let frames: Vec<_> = workspace.frames.values().filter_map(Weak::upgrade).collect();
        workspace.frames.retain(|_, frame| frame.strong_count() > 0);
        for frame in frames {
            let mut data = frame.borrow_mut();
            let old = data.rect;
            data.layout(work);
            if data.area.take_changed() {
                data.bitmap = data.area.bitmap();
                data.dirty = true;
                data.announced = false;
            }
            if (data.dirty && !data.announced) || old != data.rect {
                workspace.damage.push(old.union(&data.rect).outset(1.0));
                data.announced = true;
            }
        }
        std::mem::take(&mut workspace.damage)
    }

    pub fn locked_capture(&self) -> bool {
        self.0
            .borrow()
            .capture
            .filter(|c| matches!(c.1, Capture::Body))
            .and_then(|c| self.get(c.0))
            .is_some_and(|frame| frame.borrow().area.locked())
    }

    pub fn down(&self, target: Option<u32>, at: (f32, f32), button: Button) -> bool {
        let Some(data) = target.and_then(|id| self.get(id)) else { return false };
        let mut d = data.borrow_mut();
        let (x, y) = d.local(at);
        d.state.events.push(FrameEvent::Raise);
        d.dirty = true;
        d.announced = false;
        let body = d.body(x, y);
        let mode = if body {
            d.area.send(Input::Down { x: x - frame::BORDER, y: y - d.state.area_y(), btn: button, dbl: false });
            Capture::Body
        } else {
            let (r, fit) = (d.rect, d.fit);
            let screen = |x: f32, y: f32| ((r.x + x * fit) as i32, (r.y + y * fit) as i32);
            let reply = match button {
                Button::Left => d.state.left_down(x, y, false, &screen),
                Button::Right => d.state.right_down(x, y, &screen),
                Button::Middle => d.state.middle_down(x, y, &screen),
            };
            if reply == Reply::Move {
                Capture::Move { at, origin: (d.rect.x, d.rect.y) }
            } else {
                d.reply(reply);
                Capture::Chrome
            }
        };
        let mut workspace = self.0.borrow_mut();
        workspace.capture = Some((d.id, mode));
        workspace.focused = Some(d.id);
        true
    }

    pub fn motion(&self, target: Option<u32>, at: (f32, f32)) -> bool {
        let capture = self.0.borrow().capture;
        let Some(data) = capture.map(|c| c.0).or(target).and_then(|id| self.get(id)) else { return false };
        let mut d = data.borrow_mut();
        let (x, y) = d.local(at);
        match capture.map(|c| c.1) {
            Some(Capture::Move { at: start, origin }) => {
                let work = self.0.borrow().work;
                let old = d.rect;
                d.rect.x = (origin.0 + at.0 - start.0).clamp(work.x, (work.right() - d.rect.w).max(work.x));
                d.rect.y = (origin.1 + at.1 - start.1).clamp(work.y, (work.bottom() - d.rect.h).max(work.y));
                self.0.borrow_mut().damage.push(old.union(&d.rect).outset(1.0));
                d.dirty = true;
            }
            Some(Capture::Body) => d.area.send(Input::Move { x: x - frame::BORDER, y: y - d.state.area_y() }),
            Some(Capture::Chrome) => {
                let reply = d.state.motion(x, y, false);
                d.reply(reply);
            }
            None if d.body(x, y) => d.area.send(Input::Move { x: x - frame::BORDER, y: y - d.state.area_y() }),
            None => {
                let reply = d.state.motion(x, y, false);
                d.reply(reply);
            }
        }
        true
    }

    pub fn up(&self, at: (f32, f32), button: Button) -> bool {
        let Some((id, capture)) = self.0.borrow_mut().capture.take() else { return false };
        let Some(data) = self.get(id) else { return true };
        let mut d = data.borrow_mut();
        let (x, y) = d.local(at);
        match capture {
            Capture::Body => {
                d.area.send(Input::Move { x: x - frame::BORDER, y: y - d.state.area_y() });
                d.area.send(Input::Up { btn: button });
            }
            _ => {
                let reply = d.state.left_up(x, y);
                d.reply(reply);
            }
        }
        d.dirty = true;
        true
    }

    pub fn wheel(&self, target: Option<u32>, at: (f32, f32), notches: f32) -> bool {
        let Some(data) = target.and_then(|id| self.get(id)) else { return false };
        let mut d = data.borrow_mut();
        let (x, y) = d.local(at);
        if d.body(x, y) {
            d.area.send(Input::Wheel { x: x - frame::BORDER, y: y - d.state.area_y(), notches });
        } else {
            let reply = d.state.wheel(x, y, notches);
            d.reply(reply);
        }
        true
    }

    pub fn wants_keyboard(&self) -> bool {
        self.0.borrow().focused.and_then(|id| self.get(id)).is_some_and(|frame| frame.borrow().area.wants_keyboard())
    }

    pub fn key(&self, sym: u32, text: Option<char>) -> bool {
        let Some(data) = self.0.borrow().focused.and_then(|id| self.get(id)) else { return false };
        data.borrow().area.send(Input::Key { sym, text });
        true
    }
}

impl Data {
    fn local(&self, (x, y): (f32, f32)) -> (f32, f32) {
        ((x - self.rect.x) / self.fit, (y - self.rect.y) / self.fit)
    }

    fn body(&self, x: f32, y: f32) -> bool {
        !self.state.misc
            && frame::part_at(&self.state, x, y).is_none()
            && x >= frame::BORDER
            && x < frame::BORDER + self.state.editor.0
            && y >= self.state.area_y()
            && y < self.state.area_y() + self.state.editor.1
    }

    fn layout(&mut self, work: Rect) {
        let (w, h) = self.state.size();
        let fit = ((work.w - 8.0).max(1.0) / w).min((work.h - 8.0).max(1.0) / h).min(1.0).max(0.05);
        let (width, height) = (w * fit, h * fit);
        self.rect = Rect::new(
            self.rect.x.clamp(work.x, (work.right() - width).max(work.x)),
            self.rect.y.clamp(work.y, (work.bottom() - height).max(work.y)),
            width,
            height,
        );
        self.fit = fit;
        self.area
            .set_origin(((self.rect.x + frame::BORDER * fit) as i32, (self.rect.y + self.state.area_y() * fit) as i32));
    }

    fn reply(&mut self, reply: Reply) {
        if reply == Reply::Minimize {
            self.state.events.push(FrameEvent::Close);
        }
        if reply != Reply::None {
            self.dirty = true;
        }
    }

    fn paint(&mut self, target: &mut Canvas) {
        let (width, height) = self.state.size();
        let (w, h) = (width.ceil() as u32, height.ceil() as u32);
        if self.canvas.as_ref().is_none_or(|canvas| (canvas.pixmap.width(), canvas.pixmap.height()) != (w, h)) {
            self.canvas = Canvas::new(w, h, 1.0).ok();
            self.dirty = true;
        }
        if self.dirty {
            if let Some(canvas) = &mut self.canvas {
                canvas.begin_frame(None);
                frame::paint(canvas, &self.state);
                if !self.state.misc {
                    if let Some(bitmap) = &self.bitmap {
                        let r = Rect::new(frame::BORDER, self.state.area_y(), self.state.editor.0, self.state.editor.1);
                        canvas.push_clip(r);
                        canvas.image(r, bitmap.width as usize, bitmap.height as usize, &bitmap.pixels);
                        canvas.pop_clip();
                    }
                }
                self.image.resize(w as usize * h as usize, 0);
                canvas.copy_to_xrgb(&mut self.image);
                self.dirty = false;
                self.announced = false;
            }
        }
        target.image(self.rect, w as usize, h as usize, &self.image);
    }
}

impl Frames for AndroidFrames {
    fn open(
        &self,
        _: isize,
        info: ChannelInfo,
        editor: (f32, f32),
        _: f32,
        pos: (i32, i32),
        _: bool,
    ) -> Result<FrameWindow, String> {
        let (id, area) = gui::create_area();
        let data = Rc::new(RefCell::new(Data {
            id,
            area,
            state: frame::State::new(info, editor, false),
            rect: Rect::new(pos.0 as f32, pos.1 as f32, 0.0, 0.0),
            fit: 1.0,
            dirty: true,
            announced: false,
            bitmap: None,
            image: Vec::new(),
            canvas: None,
            workspace: Rc::downgrade(&self.0),
        }));
        data.borrow_mut().layout(self.0.borrow().work);
        self.0.borrow_mut().frames.insert(id, Rc::downgrade(&data));
        Ok(Box::new(EmbeddedFrame(data)))
    }
    fn default_position(&self, _: isize, _: f32) -> (i32, i32) {
        let work = self.0.borrow().work;
        (work.x as i32 + 12, work.y as i32 + 12)
    }
    fn stack(&self, _: isize, _: &[isize]) {}
    fn take_exposed(&self) -> bool {
        false
    }
    fn take_link(&self) -> Vec<(isize, frame::LinkMsg)> {
        frame::take_link()
    }
}

impl Frame for EmbeddedFrame {
    fn embedded_rect(&self) -> Option<Rect> {
        Some(self.0.borrow().rect)
    }
    fn paint_embedded(&self, canvas: &mut Canvas) {
        self.0.borrow_mut().paint(canvas);
    }
    fn detached(&self) -> bool {
        false
    }
    fn set_detached(&self, _: isize, _: bool) {}
    fn clip_to(&self, _: [i32; 4], _: &[[i32; 4]]) {}
    fn hwnd(&self) -> isize {
        self.0.borrow().id as isize
    }
    fn area(&self) -> *mut std::ffi::c_void {
        self.0.borrow().id as usize as *mut _
    }
    fn raise(&self) {
        self.0.borrow_mut().dirty = true;
    }
    fn set_info(&self, info: ChannelInfo) {
        let mut d = self.0.borrow_mut();
        if d.state.info != info {
            d.state.info = info;
            d.dirty = true;
        }
    }
    fn set_pages(&self, pages: Vec<PageIcon>, active: usize) {
        let mut d = self.0.borrow_mut();
        d.state.pages = pages;
        d.state.page = active;
        d.dirty = true;
    }
    fn set_page(&self, page: usize) {
        let mut d = self.0.borrow_mut();
        if d.state.page != page {
            d.state.page = page;
            d.dirty = true;
        }
    }
    fn set_hint(&self, hint: String) {
        let mut d = self.0.borrow_mut();
        if d.state.hint != hint {
            d.state.hint = hint;
            d.dirty = true;
        }
    }
    fn set_preset(&self, preset: Option<String>) {
        let mut d = self.0.borrow_mut();
        if d.state.preset != preset {
            d.state.preset = preset;
            d.dirty = true;
        }
    }
    fn set_resizable(&self, _: Option<(f32, f32)>) {} // editors fit the Android workspace; no external window resize
    fn scale(&self) -> f32 {
        1.0
    }
    fn editor_to_screen(&self, x: f32, y: f32) -> (i32, i32) {
        let d = self.0.borrow();
        ((d.rect.x + (frame::BORDER + x) * d.fit) as i32, (d.rect.y + (d.state.area_y() + y) * d.fit) as i32)
    }
    fn set_editor_size(&self, editor: (f32, f32)) {
        let mut d = self.0.borrow_mut();
        if d.state.editor != editor {
            d.state.editor = editor;
            d.dirty = true;
        }
    }
    fn set_strip(&self, strip: bool) {
        let mut d = self.0.borrow_mut();
        if d.state.strip != strip {
            d.state.strip = strip;
            d.dirty = true;
        }
    }
    fn take_events(&self) -> Vec<FrameEvent> {
        std::mem::take(&mut self.0.borrow_mut().state.events)
    }
}

impl Drop for EmbeddedFrame {
    fn drop(&mut self) {
        let d = self.0.borrow();
        gui::remove_area(d.id);
        if let Some(workspace) = d.workspace.upgrade() {
            let mut workspace = workspace.borrow_mut();
            workspace.frames.remove(&d.id);
            workspace.damage.push(d.rect.outset(1.0));
            if workspace.capture.is_some_and(|c| c.0 == d.id) {
                workspace.capture = None;
            }
            if workspace.focused == Some(d.id) {
                workspace.focused = None;
            }
        }
    }
}
