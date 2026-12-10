use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use mojave_core::ipc::{Client, Event, Request, Response, Topic};
use mojave_core::tray::{TrayItem, TrayMenuItem, TrayStatus, TrayToggle};
use mojave_ui::widgets::hbox;
use mojave_ui::{Ctx, Icon, IconView, daemon};

const ICON_SIZE: i32 = 16;
const SCROLL_STEP_PX: f64 = 30.0;

struct Entry {
    item: Rc<RefCell<TrayItem>>,
    button: gtk::Button,
}

pub struct Tray {
    pub widget: gtk::Box,
    ctx: Ctx,
    origin: Rc<Cell<(i32, i32)>>,
    entries: RefCell<Vec<Entry>>,
    paths: RefCell<Vec<String>>,
}

async fn call(req: Request) -> Result<Response, String> {
    match daemon::request(req).await {
        Ok(Response::Error { message }) => Err(message),
        Ok(r) => Ok(r),
        Err(e) => Err(e.to_string()),
    }
}

fn report(ctx: &Ctx, error: &str) {
    if !error.is_empty() {
        ctx.notify("Tray", "Tray action failed", error, None);
    }
}

fn send(ctx: &Ctx, req: Request) {
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = call(req).await {
            report(&ctx, &e);
        }
    });
}

fn send_quietly(req: Request) {
    glib::spawn_future_local(async move {
        if let Err(e) = call(req).await {
            eprintln!("mojave-shell: tray: {e}");
        }
    });
}

fn anchor(origin: (i32, i32), button: &gtk::Button) -> (i32, i32) {
    let scale = button.scale_factor() as f32;
    let point = button
        .root()
        .and_then(|root| button.compute_point(&root, &graphene::Point::new(0.0, button.height() as f32)))
        .unwrap_or_else(graphene::Point::zero);
    (origin.0 + (point.x() * scale).round() as i32, origin.1 + (point.y() * scale).round() as i32)
}

fn scroll_steps(acc: &Cell<f64>, dy: f64) -> i32 {
    let mut total = acc.get();
    if total * dy < 0.0 {
        total = 0.0;
    }
    total += dy;
    let steps = total.trunc();
    acc.set(total - steps);
    steps as i32
}

fn build_menu(items: &[TrayMenuItem], group: &gio::SimpleActionGroup, click: &Rc<dyn Fn(i32)>) -> gio::Menu {
    let menu = gio::Menu::new();
    let mut section = gio::Menu::new();
    for item in items {
        if item.separator {
            if section.n_items() > 0 {
                menu.append_section(None, &section);
                section = gio::Menu::new();
            }
            continue;
        }
        if !item.children.is_empty() {
            section.append_submenu(Some(&item.label), &build_menu(&item.children, group, click));
            continue;
        }
        let name = format!("i{}", item.id);
        let action = match item.toggle {
            Some(TrayToggle::Check(on) | TrayToggle::Radio(on)) => {
                gio::SimpleAction::new_stateful(&name, None, &on.to_variant())
            }
            None => gio::SimpleAction::new(&name, None),
        };
        action.set_enabled(item.enabled);
        let (click, id, radio) = (click.clone(), item.id, matches!(item.toggle, Some(TrayToggle::Radio(_))));
        action.connect_activate(move |a, _| {
            if radio {
                a.set_state(&true.to_variant());
            }
            click(id);
        });
        group.add_action(&action);
        section.append(Some(&item.label), Some(&format!("tray.{name}")));
    }
    if section.n_items() > 0 {
        menu.append_section(None, &section);
    }
    menu
}

async fn open_menu(ctx: Ctx, id: String, button: gtk::Button) {
    let items = match call(Request::TrayMenu { id: id.clone() }).await {
        Ok(Response::TrayMenu(items)) => items,
        Ok(_) => return,
        Err(e) => return report(&ctx, &e),
    };
    if items.is_empty() {
        return;
    }
    let click: Rc<dyn Fn(i32)> = {
        let ctx = ctx.clone();
        Rc::new(move |item| send(&ctx, Request::TrayMenuClick { id: id.clone(), item }))
    };
    let group = gio::SimpleActionGroup::new();
    let menu = build_menu(&items, &group, &click);
    button.insert_action_group("tray", Some(&group));
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.set_has_arrow(false);
    popover.set_parent(&button);
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

fn snapshot() -> Option<Event> {
    match Client::connect().ok()?.call(Request::Tray).ok()? {
        Response::Tray(items) => Some(Event::Tray(items)),
        _ => None,
    }
}

impl Tray {
    pub fn new(ctx: &Ctx, origin: Rc<Cell<(i32, i32)>>) -> Rc<Tray> {
        let widget = hbox(2);
        widget.set_valign(gtk::Align::Center);
        widget.set_visible(false);
        let tray =
            Rc::new(Tray { widget, ctx: ctx.clone(), origin, entries: RefCell::default(), paths: RefCell::default() });

        let rx = daemon::subscribe_then(vec![Topic::Tray], snapshot);
        let t = tray.clone();
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                if let Event::Tray(items) = event {
                    t.update(items);
                }
            }
        });
        tray
    }

    fn update(&self, items: Vec<TrayItem>) {
        let mut old = self.entries.take();
        let mut next: Vec<Entry> = Vec::with_capacity(items.len());
        let mut prev: Option<gtk::Button> = None;
        for item in items {
            let entry = match old.iter().position(|e| e.item.borrow().id == item.id) {
                Some(i) => {
                    let entry = old.swap_remove(i);
                    if *entry.item.borrow() != item {
                        self.apply(&entry.button, &item, Some(&entry.item.borrow()));
                        *entry.item.borrow_mut() = item;
                    }
                    entry
                }
                None => {
                    let entry = self.build(item);
                    self.widget.append(&entry.button);
                    entry
                }
            };
            self.widget.reorder_child_after(&entry.button, prev.as_ref());
            prev = Some(entry.button.clone());
            next.push(entry);
        }
        for e in old {
            self.widget.remove(&e.button);
        }
        self.widget.set_visible(next.iter().any(|e| e.item.borrow().status != TrayStatus::Passive));
        *self.entries.borrow_mut() = next;
    }

    fn icon(&self, item: &TrayItem) -> gtk::Widget {
        let theme = gdk::Display::default().map(|d| gtk::IconTheme::for_display(&d));
        if let (Some(theme), Some(path)) = (&theme, item.icon_theme_path.as_deref().filter(|p| !p.is_empty())) {
            let mut paths = self.paths.borrow_mut();
            if !paths.iter().any(|p| p == path) {
                theme.add_search_path(path);
                paths.push(path.to_owned());
            }
        }
        if let (Some(theme), Some(name)) = (&theme, item.icon_name.as_deref().filter(|n| !n.is_empty()))
            && theme.has_icon(name)
        {
            return gtk::Image::builder().icon_name(name).pixel_size(ICON_SIZE).build().upcast();
        }
        if let Some(p) = item
            .icon_pixmap
            .as_ref()
            .filter(|p| p.width > 0 && p.height > 0 && p.argb.len() == p.width as usize * p.height as usize * 4)
        {
            let texture = gdk::MemoryTexture::new(
                p.width,
                p.height,
                gdk::MemoryFormat::A8r8g8b8,
                &glib::Bytes::from(&p.argb),
                p.width as usize * 4,
            );
            return gtk::Image::builder().paintable(&texture).pixel_size(ICON_SIZE).build().upcast();
        }
        IconView::new(Icon::Info, ICON_SIZE).widget.upcast()
    }

    fn apply(&self, button: &gtk::Button, item: &TrayItem, old: Option<&TrayItem>) {
        let icon_changed = old.is_none_or(|o| {
            (&o.icon_name, &o.icon_theme_path, &o.icon_pixmap)
                != (&item.icon_name, &item.icon_theme_path, &item.icon_pixmap)
        });
        if icon_changed {
            button.set_child(Some(&self.icon(item)));
        }
        let tip = item.tooltip.as_deref().filter(|t| !t.is_empty()).unwrap_or(&item.title);
        button.set_tooltip_text(Some(tip));
        let name = if item.title.is_empty() { tip } else { &item.title };
        button.update_property(&[gtk::accessible::Property::Label(name)]);
        button.set_visible(item.status != TrayStatus::Passive);
        if item.status == TrayStatus::NeedsAttention {
            button.add_css_class("mj-attention");
        } else {
            button.remove_css_class("mj-attention");
        }
    }

    fn build(&self, item: TrayItem) -> Entry {
        let button = gtk::Button::builder()
            .css_classes(["mj-icon-button", "flat", "mj-bar-item"])
            .valign(gtk::Align::Center)
            .build();
        self.apply(&button, &item, None);
        let item = Rc::new(RefCell::new(item));

        let context_menu = {
            let (ctx, item, origin, button) = (self.ctx.clone(), item.clone(), self.origin.clone(), button.downgrade());
            move || {
                let Some(button) = button.upgrade() else { return };
                let (id, has_menu) = {
                    let item = item.borrow();
                    (item.id.clone(), item.has_menu)
                };
                if has_menu {
                    glib::spawn_future_local(open_menu(ctx.clone(), id, button));
                } else {
                    let (x, y) = anchor(origin.get(), &button);
                    send(&ctx, Request::TrayContextMenu { id, x, y });
                }
            }
        };

        {
            let (ctx, item, origin, context_menu) =
                (self.ctx.clone(), item.clone(), self.origin.clone(), context_menu.clone());
            button.connect_clicked(move |button| {
                let (id, has_menu, item_is_menu) = {
                    let item = item.borrow();
                    (item.id.clone(), item.has_menu, item.item_is_menu)
                };
                if item_is_menu {
                    return context_menu();
                }
                let (x, y) = anchor(origin.get(), button);
                let (ctx, context_menu) = (ctx.clone(), context_menu.clone());
                glib::spawn_future_local(async move {
                    if let Err(e) = call(Request::TrayActivate { id, x, y }).await {
                        if has_menu { context_menu() } else { report(&ctx, &e) }
                    }
                });
            });
        }

        let click = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        {
            let (item, origin) = (item.clone(), self.origin.clone());
            click.connect_released(move |g, _, _, _| match g.current_button() {
                gdk::BUTTON_SECONDARY => context_menu(),
                gdk::BUTTON_MIDDLE => {
                    let Some(button) = g.widget().and_downcast::<gtk::Button>() else { return };
                    let (x, y) = anchor(origin.get(), &button);
                    send_quietly(Request::TraySecondaryActivate { id: item.borrow().id.clone(), x, y });
                }
                _ => {}
            });
        }
        button.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let acc = Rc::new(Cell::new(0.0));
        {
            let (item, acc) = (item.clone(), acc.clone());
            scroll.connect_scroll(move |ctl, _, dy| {
                let dy = if ctl.unit() == gdk::ScrollUnit::Surface { dy / SCROLL_STEP_PX } else { dy };
                let delta = scroll_steps(&acc, dy);
                if delta != 0 {
                    send_quietly(Request::TrayScroll { id: item.borrow().id.clone(), delta, vertical: true });
                }
                glib::Propagation::Stop
            });
        }
        scroll.connect_scroll_end(move |_| acc.set(0.0));
        button.add_controller(scroll);
        Entry { item, button }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touchpad_scrolling_sends_whole_steps() {
        let acc = Cell::new(0.0);
        let sent: Vec<i32> = [0.3, 0.3, 0.3, 0.3, 0.3].into_iter().map(|dy| scroll_steps(&acc, dy)).collect();
        assert_eq!(sent, [0, 0, 0, 1, 0]);
        assert!((acc.get() - 0.5).abs() < 1e-9);
        assert_eq!(scroll_steps(&acc, -0.6), 0);
        assert_eq!(scroll_steps(&acc, -0.6), -1);
        let wheel = Cell::new(0.0);
        assert_eq!(scroll_steps(&wheel, 1.0), 1);
        assert_eq!(scroll_steps(&wheel, 3.4), 3);
    }
}
