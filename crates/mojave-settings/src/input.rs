use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::Input;
use mojave_core::system::PointerDevice;
use mojave_platform::PlatformError;
use mojave_ui::{Ctx, widgets};

use crate::displays::{clear, reload_daemon};
use crate::form::{self, row};

const POLL: Duration = Duration::from_secs(10);
const DEBOUNCE: Duration = Duration::from_millis(300);

const LIBINPUT_HINT: &str = "Install xf86-input-libinput and restart X to use these settings.";

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    let notice = widgets::caption("");
    notice.set_margin_top(8);
    notice.set_visible(false);
    col.append(&notice);

    let touchpad_note = widgets::caption("");
    touchpad_note.set_visible(false);
    let touchpad = form::group(
        &col,
        "Touchpad",
        &[
            row(
                "Tap to click",
                &form::switch(ctx, |c| c.input.tap_to_click, |c, v| c.input.tap_to_click = v).widget,
                "A light tap counts as a click.",
            ),
            row(
                "Disable while typing",
                &form::switch(ctx, |c| c.input.disable_while_typing, |c, v| c.input.disable_while_typing = v).widget,
                "Ignores the touchpad for a moment after each key press.",
            ),
        ],
    );
    touchpad.append(&touchpad_note);
    let pointer = form::group(
        &col,
        "Pointer",
        &[
            row(
                "Natural scrolling",
                &form::switch(ctx, |c| c.input.natural_scrolling, |c, v| c.input.natural_scrolling = v).widget,
                "Content moves with your fingers, as on a phone.",
            ),
            row(
                "Pointer speed",
                &form::scale(
                    ctx,
                    (-1.0, 1.0, 0.05),
                    |v| format!("{v:.2}"),
                    |c| c.input.pointer_speed,
                    |c, v| c.input.pointer_speed = v,
                ),
                "From slowest (−1) to fastest (1); 0 is the driver default.",
            ),
        ],
    );
    let devices = form::group(&col, "Devices", &[]);

    let shown: Rc<RefCell<Option<Vec<PointerDevice>>>> = Rc::default();
    let refresh = {
        let (ctx, notice, touchpad, pointer, devices) =
            (ctx.clone(), notice.clone(), touchpad.clone(), pointer.clone(), devices.clone());
        move || {
            let backend = ctx.platform.input.clone();
            let (notice, touchpad_note, touchpad, pointer, devices, shown) = (
                notice.clone(),
                touchpad_note.clone(),
                touchpad.clone(),
                pointer.clone(),
                devices.clone(),
                shown.clone(),
            );
            glib::spawn_future_local(async move {
                let r = gtk::gio::spawn_blocking(move || backend.pointers()).await;
                let list = match r {
                    Ok(Ok(list)) => list,
                    Ok(Err(PlatformError::Unsupported(_))) => {
                        touchpad.set_sensitive(false);
                        pointer.set_sensitive(false);
                        clear(&devices);
                        devices.append(&row("Not available on this platform", &widgets::hbox(0), ""));
                        return;
                    }
                    Ok(Err(e)) => {
                        notice.set_text(&format!("Couldn't list pointing devices: {e}."));
                        notice.set_visible(true);
                        return;
                    }
                    Err(_) => return,
                };
                if shown.borrow().as_ref() == Some(&list) {
                    return;
                }
                notice.set_visible(false);
                clear(&devices);
                if list.is_empty() {
                    devices.append(&row("No mouse or touchpad found", &widgets::hbox(0), ""));
                }
                for d in &list {
                    let kind = widgets::label(if d.touchpad { "Touchpad" } else { "Mouse" }, &["mj-dim"]);
                    let caption = if d.features.any() {
                        String::new()
                    } else {
                        format!("Not driven by libinput, so these settings don't reach it. {LIBINPUT_HINT}")
                    };
                    devices.append(&row(&d.name, &kind, &caption));
                }
                let pads: Vec<&PointerDevice> = list.iter().filter(|d| d.touchpad).collect();
                let tappable = pads.iter().any(|d| d.features.tap_to_click || d.features.disable_while_typing);
                let note = match (pads.is_empty(), tappable) {
                    (true, _) => Some("No touchpad found.".to_owned()),
                    (false, false) => Some(format!("The touchpad's driver ignores these settings. {LIBINPUT_HINT}")),
                    (false, true) => None,
                };
                touchpad_note.set_text(note.as_deref().unwrap_or_default());
                touchpad_note.set_visible(note.is_some());
                *shown.borrow_mut() = Some(list);
            });
        }
    };
    form::while_mapped(&devices, POLL, refresh);

    let last: Rc<RefCell<Input>> = Rc::new(RefCell::new(ctx.config.get().input.clone()));
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let c = ctx.clone();
    form::on_config(ctx, &devices, move |_, cfg| {
        if *last.borrow() == cfg.input {
            return;
        }
        *last.borrow_mut() = cfg.input.clone();
        let (c, notice, slot) = (c.clone(), notice.clone(), pending.clone());
        let id = glib::timeout_add_local_once(DEBOUNCE, move || {
            slot.take();
            glib::spawn_future_local(async move {
                if reload_daemon(&c).await {
                    return;
                }
                let (backend, input) = (c.platform.input.clone(), c.config.get().input.clone());
                match gtk::gio::spawn_blocking(move || backend.apply(&input)).await {
                    Ok(Err(e)) if !matches!(e, PlatformError::Unsupported(_)) => {
                        notice.set_text(&format!("Saved, but not applied: {e}."));
                        notice.set_visible(true);
                    }
                    _ => {}
                }
            });
        });
        if let Some(old) = pending.replace(Some(id)) {
            old.remove();
        }
    });
    sw.upcast()
}
