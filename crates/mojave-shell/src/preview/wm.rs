use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use mojave_core::config::{Config, Direction};
use mojave_core::system::{WindowInfo, WorkspaceInfo};
use mojave_core::tiling::{Desktop, LayoutParams, Rect, WindowId};
use mojave_ui::Ctx;

use crate::tile_layout::TileLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppKind {
    Files,
    Monitor,
    Settings,
    Console,
}

impl AppKind {
    pub fn single_instance(self) -> bool {
        matches!(self, AppKind::Settings | AppKind::Monitor)
    }

    fn class(self) -> &'static str {
        match self {
            AppKind::Files => "mojave-files",
            AppKind::Monitor => "mojave-monitor",
            AppKind::Settings => "mojave-settings",
            AppKind::Console => "Alacritty",
        }
    }
}

struct Win {
    kind: AppKind,
    frame: gtk::Box,
    title: Rc<RefCell<String>>,
}

struct Inner {
    ctx: Ctx,
    desktop: RefCell<Desktop>,
    windows: RefCell<HashMap<WindowId, Win>>,
    areas: RefCell<Vec<gtk::Box>>,
    stack: gtk::Stack,
    next_id: Cell<WindowId>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    focus_order: RefCell<Vec<WindowId>>,
}

#[derive(Clone)]
pub struct Wm(Rc<Inner>);

fn params(cfg: &Config, w: f64, h: f64) -> LayoutParams {
    LayoutParams {
        area: Rect::new(0.0, 0.0, w, h),
        gap: f64::from(cfg.tiling.window_gap),
        ratio: cfg.tiling.split_ratio.clamp(0.1, 0.9),
        gapless_monocle: cfg.tiling.gapless_monocle,
    }
}

impl Wm {
    pub fn new(ctx: &Ctx) -> Self {
        let count = ctx.config.get().tiling.workspaces.max(1) as usize;
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(140)
            .hexpand(true)
            .vexpand(true)
            .build();
        let wm = Wm(Rc::new(Inner {
            ctx: ctx.clone(),
            desktop: RefCell::new(Desktop::new(count)),
            windows: RefCell::default(),
            areas: RefCell::default(),
            stack,
            next_id: Cell::new(1),
            listeners: RefCell::default(),
            focus_order: RefCell::default(),
        }));
        wm.sync_areas();
        let frames = gtk::CssProvider::new();
        let frame_css = |t: &mojave_core::config::Tiling| {
            format!(
                ".mj-window {{ border-width: {}px; border-radius: {}px; }}\n\
                 .mj-window.monocle {{ border-radius: 0; }}\n",
                t.border_width, t.corner_radius
            )
        };
        let last = RefCell::new(frame_css(&ctx.config.get().tiling));
        frames.load_from_string(&last.borrow());
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &frames, mojave_ui::theme::STYLE_LAYER_PRIORITY);
        }
        let weak = Rc::downgrade(&wm.0);
        ctx.config.connect_changed(move |cfg| {
            let css = frame_css(&cfg.tiling);
            if *last.borrow() != css {
                frames.load_from_string(&css);
                *last.borrow_mut() = css;
            }
            if let Some(inner) = weak.upgrade() {
                let wm = Wm(inner);
                wm.resize(cfg.tiling.workspaces.max(1) as usize);
                wm.relayout();
            }
        });
        wm
    }

    pub fn widget(&self) -> &gtk::Stack {
        &self.0.stack
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }

    fn changed(&self) {
        if let Some(id) = self.0.desktop.borrow().active().focused() {
            let mut order = self.0.focus_order.borrow_mut();
            order.retain(|o| *o != id);
            order.insert(0, id);
        }
        self.relayout();
        let ls: Vec<_> = self.0.listeners.borrow().clone();
        for l in ls {
            l();
        }
    }

    fn layout_params(&self) -> LayoutParams {
        let s = &self.0.stack;
        params(&self.0.ctx.config.get(), f64::from(s.width().max(400)), f64::from(s.height().max(300)))
    }

    fn sync_areas(&self) {
        let want = self.0.desktop.borrow().workspaces.len();
        let mut areas = self.0.areas.borrow_mut();
        while areas.len() < want {
            let index = areas.len();
            let area = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let weak = Rc::downgrade(&self.0);
            area.set_layout_manager(Some(TileLayout::new(move |w, h| {
                let Some(inner) = weak.upgrade() else { return Vec::new() };
                let p = params(&inner.ctx.config.get(), f64::from(w), f64::from(h));
                let desktop = inner.desktop.borrow();
                let Some(ws) = desktop.workspaces.get(index) else { return Vec::new() };
                let wins = inner.windows.borrow();
                ws.layout(&p)
                    .into_iter()
                    .filter_map(|(id, r)| wins.get(&id).map(|w| (w.frame.clone().upcast(), r)))
                    .collect()
            })));
            self.0.stack.add_named(&area, Some(&format!("ws{index}")));
            areas.push(area);
        }
        while areas.len() > want {
            let area = areas.pop().expect("len > want");
            self.0.stack.remove(&area);
        }
    }

    fn resize(&self, count: usize) {
        if count == self.0.desktop.borrow().workspaces.len() {
            return;
        }
        let p = self.layout_params();
        self.0.desktop.borrow_mut().resize(count, &p);

        let placement: Vec<(WindowId, usize)> = {
            let d = self.0.desktop.borrow();
            self.0.windows.borrow().keys().filter_map(|id| d.workspace_of(*id).map(|ws| (*id, ws))).collect()
        };
        self.sync_areas();
        for (id, ws) in placement {
            self.place_frame(id, ws);
        }
        self.show_active();
        self.changed();
    }

    fn place_frame(&self, id: WindowId, ws: usize) {
        let wins = self.0.windows.borrow();
        let Some(win) = wins.get(&id) else { return };
        let areas = self.0.areas.borrow();
        let target = &areas[ws];
        if win.frame.parent().as_ref() != Some(target.upcast_ref()) {
            if let Some(parent) = win.frame.parent().and_downcast::<gtk::Box>() {
                parent.remove(&win.frame);
            }
            target.append(&win.frame);
        }
    }

    fn show_active(&self) {
        let active = self.0.desktop.borrow().active;
        if let Some(area) = self.0.areas.borrow().get(active) {
            self.0.stack.set_visible_child(area);
        }
    }

    pub fn relayout(&self) {
        let d = self.0.desktop.borrow();
        let cfg = self.0.ctx.config.get();
        for (ws_index, ws) in d.workspaces.iter().enumerate() {
            let single = ws.windows().len() == 1;
            for id in ws.windows() {
                if let Some(w) = self.0.windows.borrow().get(&id) {
                    let focused = ws_index == d.active && ws.focused() == Some(id);
                    set_class(&w.frame, "focused", focused && !(single && cfg.tiling.gapless_monocle));
                    set_class(&w.frame, "monocle", cfg.tiling.gapless_monocle && (single || ws.monocle));
                }
            }
        }
        for a in self.0.areas.borrow().iter() {
            a.queue_allocate();
        }
    }

    pub fn open(&self, kind: AppKind, content: gtk::Widget, title: Rc<RefCell<String>>) -> WindowId {
        let id = self.0.next_id.get();
        self.0.next_id.set(id + 1);

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("mj-window");
        frame.set_overflow(gtk::Overflow::Hidden);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::External)
            .child(&content)
            .hexpand(true)
            .vexpand(true)
            .build();
        frame.append(&scroller);

        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&self.0);
        click.connect_pressed(move |_, _, _, _| {
            if let Some(inner) = weak.upgrade() {
                Wm(inner).focus(id);
            }
        });
        frame.add_controller(click);

        let hover = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&self.0);
        hover.connect_enter(move |_, _, _| {
            if let Some(inner) = weak.upgrade()
                && inner.ctx.config.get().tiling.focus_follows_pointer
            {
                Wm(inner).focus(id);
            }
        });
        frame.add_controller(hover);

        self.0.windows.borrow_mut().insert(id, Win { kind, frame: frame.clone(), title });
        let p = self.layout_params();
        let active = {
            let mut d = self.0.desktop.borrow_mut();
            d.active_mut().insert(id, &p);
            d.active
        };
        self.place_frame(id, active);
        self.changed();
        content.child_focus(gtk::DirectionType::TabForward);
        id
    }

    pub fn find(&self, kind: AppKind) -> Option<WindowId> {
        self.0.windows.borrow().iter().find(|(_, w)| w.kind == kind).map(|(id, _)| *id)
    }

    pub fn focus(&self, id: WindowId) {
        let changed = {
            let mut d = self.0.desktop.borrow_mut();
            let Some(ws) = d.workspace_of(id) else { return };
            let switched = d.switch(ws);
            let refocused = d.workspaces[ws].focused() != Some(id);
            d.workspaces[ws].focus(id);
            switched || refocused
        };
        if changed {
            self.show_active();
            self.changed();
        }
    }

    pub fn close_focused(&self) {
        let id = self.0.desktop.borrow().active().focused();
        if let Some(id) = id {
            self.close(id);
        }
    }

    pub fn close(&self, id: WindowId) {
        if let Some(ws) = self.0.desktop.borrow().workspace_of(id) {
            self.0.desktop.borrow_mut().workspaces[ws].remove(id);
        }
        if let Some(win) = self.0.windows.borrow_mut().remove(&id)
            && let Some(parent) = win.frame.parent().and_downcast::<gtk::Box>()
        {
            parent.remove(&win.frame);
        }
        self.changed();
    }

    pub fn switch(&self, index: usize) {
        if self.0.desktop.borrow_mut().switch(index) {
            self.show_active();
            self.changed();
        }
    }

    pub fn move_focused(&self, index: usize) {
        let p = self.layout_params();
        let moved = self.0.desktop.borrow_mut().move_focused(index, &p);
        if let Some(id) = moved {
            self.place_frame(id, index);
            self.changed();
        }
    }

    pub fn focus_dir(&self, dir: Direction) {
        let p = self.layout_params();
        if self.0.desktop.borrow_mut().active_mut().focus_dir(dir, &p).is_some() {
            self.changed();
        }
    }

    pub fn swap_dir(&self, dir: Direction) {
        let p = self.layout_params();
        if self.0.desktop.borrow_mut().active_mut().swap_dir(dir, &p) {
            self.changed();
        }
    }

    pub fn toggle_monocle(&self) {
        {
            let mut d = self.0.desktop.borrow_mut();
            let ws = d.active_mut();
            ws.monocle = !ws.monocle;
        }
        self.changed();
    }

    pub fn workspaces(&self) -> Vec<WorkspaceInfo> {
        let d = self.0.desktop.borrow();
        d.workspaces
            .iter()
            .enumerate()
            .map(|(i, ws)| WorkspaceInfo {
                index: i as u32,
                name: (i + 1).to_string(),
                occupied: !ws.is_empty(),
                focused: i == d.active,
                urgent: false,
            })
            .collect()
    }

    pub fn windows(&self) -> Vec<WindowInfo> {
        let d = self.0.desktop.borrow();
        let wins = self.0.windows.borrow();
        let order = self.0.focus_order.borrow();
        let focused = d.active().focused();
        d.workspaces
            .iter()
            .enumerate()
            .flat_map(|(desktop, ws)| ws.windows().into_iter().map(move |id| (desktop, id)))
            .filter_map(|(desktop, id)| {
                let w = wins.get(&id)?;
                Some(WindowInfo {
                    id,
                    desktop: desktop as u32,
                    title: w.title.borrow().clone(),
                    class: w.kind.class().into(),
                    focused: focused == Some(id),
                    recency: order.iter().position(|o| *o == id).unwrap_or(order.len()) as u32,
                })
            })
            .collect()
    }

    pub fn title_changed(&self) {
        let ls: Vec<_> = self.0.listeners.borrow().clone();
        for l in ls {
            l();
        }
    }
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}
