use std::cell::RefCell;
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use mojave_core::ipc::{Event, Request, Response, Topic};
use mojave_core::tray::{TrayItem, TrayMenuItem, TrayStatus, TrayToggle};
use mojave_ui::widgets::hbox;
use mojave_ui::{Ctx, Icon, IconView, daemon};

const ICON_SIZE: i32 = 16;

pub struct Tray {
    pub widget: gtk::Box,
    ctx: Ctx,
    entries: RefCell<Vec<(TrayItem, gtk::Button)>>,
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

impl Tray {
    pub fn new(ctx: &Ctx) -> Rc<Tray> {
        let widget = hbox(2);
        widget.set_valign(gtk::Align::Center);
        widget.set_visible(false);
        let tray = Rc::new(Tray { widget, ctx: ctx.clone(), entries: RefCell::default(), paths: RefCell::default() });

        let rx = daemon::subscribe(vec![Topic::Tray]);
        let t = tray.clone();
        glib::spawn_future_local(async move {
            if let Ok(Response::Tray(items)) = call(Request::Tray).await {
                t.update(items);
            }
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
        let mut next: Vec<(TrayItem, gtk::Button)> = Vec::with_capacity(items.len());
        let mut prev: Option<gtk::Button> = None;
        for item in items {
            let reuse = old.iter().position(|(o, _)| *o == item).map(|i| old.swap_remove(i).1);
            let button = match reuse {
                Some(b) => b,
                None => {
                    if let Some(i) = old.iter().position(|(o, _)| o.id == item.id) {
                        self.widget.remove(&old.swap_remove(i).1);
                    }
                    let b = self.build_button(&item);
                    self.widget.append(&b);
                    b
                }
            };
            self.widget.reorder_child_after(&button, prev.as_ref());
            prev = Some(button.clone());
            next.push((item, button));
        }
        for (_, b) in old {
            self.widget.remove(&b);
        }
        self.widget.set_visible(next.iter().any(|(i, _)| i.status != TrayStatus::Passive));
        *self.entries.borrow_mut() = next;
    }

    fn icon(&self, item: &TrayItem) -> gtk::Widget {
        let theme = gtk::gdk::Display::default().map(|d| gtk::IconTheme::for_display(&d));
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
            let texture = gtk::gdk::MemoryTexture::new(
                p.width,
                p.height,
                gtk::gdk::MemoryFormat::A8r8g8b8,
                &glib::Bytes::from(&p.argb),
                p.width as usize * 4,
            );
            return gtk::Image::builder().paintable(&texture).pixel_size(ICON_SIZE).build().upcast();
        }
        IconView::new(Icon::Info, ICON_SIZE).widget.upcast()
    }

    fn build_button(&self, item: &TrayItem) -> gtk::Button {
        let tip = item.tooltip.as_deref().filter(|t| !t.is_empty()).unwrap_or(&item.title);
        let button = gtk::Button::builder()
            .child(&self.icon(item))
            .tooltip_text(tip)
            .css_classes(["mj-icon-button", "flat"])
            .valign(gtk::Align::Center)
            .visible(item.status != TrayStatus::Passive)
            .build();
        button.update_property(&[gtk::accessible::Property::Label(if item.title.is_empty() {
            tip
        } else {
            &item.title
        })]);
        if item.status == TrayStatus::NeedsAttention {
            button.add_css_class("mj-attention");
        }

        let (ctx, id, has_menu, item_is_menu) = (self.ctx.clone(), item.id.clone(), item.has_menu, item.item_is_menu);
        let menu = {
            let (ctx, id, button) = (ctx.clone(), id.clone(), button.clone());
            move || {
                glib::spawn_future_local(open_menu(ctx.clone(), id.clone(), button.clone()));
            }
        };

        {
            let (ctx, id, menu) = (ctx.clone(), id.clone(), menu.clone());
            button.connect_clicked(move |_| {
                if item_is_menu {
                    return menu();
                }
                let (ctx, id, menu) = (ctx.clone(), id.clone(), menu.clone());
                glib::spawn_future_local(async move {
                    if let Err(e) = call(Request::TrayActivate { id, x: 0, y: 0 }).await {
                        if has_menu { menu() } else { report(&ctx, &e) }
                    }
                });
            });
        }

        let click = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        {
            let (ctx, id) = (ctx.clone(), id.clone());
            click.connect_released(move |g, _, _, _| match g.current_button() {
                gtk::gdk::BUTTON_SECONDARY if has_menu => menu(),
                gtk::gdk::BUTTON_SECONDARY | gtk::gdk::BUTTON_MIDDLE => {
                    send(&ctx, Request::TraySecondaryActivate { id: id.clone(), x: 0, y: 0 })
                }
                _ => {}
            });
        }
        button.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(move |_, _, dy| {
            let delta = if dy > 0.0 { 1 } else { -1 };
            send(&ctx, Request::TrayScroll { id: id.clone(), delta, vertical: true });
            glib::Propagation::Stop
        });
        button.add_controller(scroll);
        button
    }
}
