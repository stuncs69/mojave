use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::{Keybinding, Keybindings};
use mojave_ui::widgets;
use mojave_ui::{Ctx, Icon};

use crate::form;

const MODIFIERS: [&str; 12] =
    ["super", "alt", "ctrl", "shift", "hyper", "meta", "mod1", "mod2", "mod3", "mod4", "mod5", "mode_switch"];

pub fn normalize_chord(text: &str) -> Result<String, String> {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) || parts.len() < 2 {
        return Err("Use the form `modifier + key`, e.g. `super + Return`.".into());
    }
    let (key, mods) = parts.split_last().expect("two or more parts");
    if let Some(m) = mods.iter().find(|m| !MODIFIERS.contains(&m.to_ascii_lowercase().as_str())) {
        return Err(format!("`{m}` is not a modifier (super, alt, ctrl, shift, mod1–mod5)."));
    }
    if MODIFIERS.contains(&key.to_ascii_lowercase().as_str()) {
        return Err("The chord needs a key after its modifiers.".into());
    }
    if key.contains(char::is_whitespace) {
        return Err(format!("`{key}` is not a single key name."));
    }
    let mut out: Vec<String> = mods.iter().map(|m| m.to_ascii_lowercase()).collect();
    out.push((*key).to_string());
    Ok(out.join(" + "))
}

fn keycaps(chord: &str) -> gtk::Box {
    let b = widgets::hbox(3);
    for part in chord.split('+').map(str::trim) {
        b.append(&widgets::kbd(part));
    }
    b
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();

    let head = widgets::hbox(8);
    let count = widgets::label("", &["mj-dim"]);
    count.set_hexpand(true);
    head.append(&count);
    let reset = widgets::button(Some(Icon::Refresh), "Reset to defaults");
    head.append(&reset);
    col.append(&head);

    let mut note = String::from("Click a chord to edit it; Enter saves, Escape cancels. ");
    if ctx.preview {
        note.push_str("In the preview `super` maps to Ctrl. ");
    }
    note.push_str("On FreeBSD bindings are written to sxhkdrc.");
    let cap = widgets::caption(&note);
    cap.set_margin_top(4);
    col.append(&cap);

    col.append(&widgets::section("Bindings"));
    let card = widgets::vbox(0);
    card.add_css_class("mj-card");
    col.append(&card);

    let shown: Rc<RefCell<Option<Keybindings>>> = Rc::default();
    let refresh = {
        let (ctx, card, count, reset, shown) =
            (ctx.clone(), card.downgrade(), count.downgrade(), reset.downgrade(), shown.clone());
        move |kb: &Keybindings| {
            let (Some(card), Some(count), Some(reset)) = (card.upgrade(), count.upgrade(), reset.upgrade()) else {
                return;
            };
            if shown.borrow().as_ref() == Some(kb) {
                return;
            }
            *shown.borrow_mut() = Some(kb.clone());
            while let Some(child) = card.first_child() {
                card.remove(&child);
            }
            for (i, b) in kb.0.iter().enumerate() {
                card.append(&binding_row(&ctx, i, b));
            }
            count.set_text(&format!("{} bindings", kb.0.len()));
            reset.set_sensitive(*kb != Keybindings::default());
        }
    };
    refresh(&ctx.config.get().keybindings);
    let r = refresh.clone();
    ctx.config.connect_changed(move |c| r(&c.keybindings));
    let c = ctx.clone();
    reset.connect_clicked(move |_| c.config.update(|cfg| cfg.keybindings = Keybindings::default()));
    sw.upcast()
}

fn binding_row(ctx: &Ctx, index: usize, kb: &Keybinding) -> gtk::Box {
    let outer = widgets::vbox(2);
    outer.add_css_class("mj-row");
    let line = widgets::hbox(12);
    line.set_vexpand(true);
    outer.set_vexpand(false);
    let action = widgets::label(&kb.action.label(), &[]);
    action.set_hexpand(true);
    action.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&action);

    let stack = gtk::Stack::new();
    stack.set_hhomogeneous(false);
    let view = gtk::Button::builder().child(&keycaps(&kb.chord)).css_classes(["flat", "mj-chord"]).build();
    view.set_tooltip_text(Some("Edit chord"));
    view.update_property(&[gtk::accessible::Property::Label(&format!("{}: {}", kb.action.label(), kb.chord))]);
    let entry = gtk::Entry::builder().width_chars(20).max_width_chars(20).css_classes(["mj-mono"]).build();
    stack.add_named(&view, Some("view"));
    stack.add_named(&entry, Some("edit"));
    line.append(&stack);
    outer.append(&line);

    let error = widgets::caption("");
    error.add_css_class("mj-error");
    error.set_visible(false);
    outer.append(&error);

    let chord = kb.chord.clone();

    let cancel = Rc::new(glib::clone!(
        #[weak]
        stack,
        #[weak]
        entry,
        #[weak]
        error,
        #[weak]
        view,
        move || {
            if stack.visible_child_name().as_deref() == Some("edit") {
                stack.set_visible_child_name("view");
                entry.remove_css_class("error");
                error.set_visible(false);
                view.grab_focus();
            }
        }
    ));

    view.connect_clicked(glib::clone!(
        #[weak]
        stack,
        #[weak]
        entry,
        move |_| {
            entry.set_text(&chord);
            stack.set_visible_child_name("edit");
            entry.grab_focus();
        }
    ));

    let (c, err, done) = (ctx.clone(), error.clone(), cancel.clone());
    entry.connect_activate(move |e| {
        let result = normalize_chord(&e.text()).and_then(|chord| {
            let cfg = c.config.get();
            match cfg.keybindings.0.iter().enumerate().find(|(i, b)| *i != index && b.chord == chord) {
                Some((_, other)) => Err(format!("Already bound to “{}”.", other.action.label())),
                None => Ok(chord),
            }
        });
        match result {
            Ok(chord) => {
                done();
                c.config.update(|cfg| {
                    if let Some(b) = cfg.keybindings.0.get_mut(index) {
                        b.chord = chord;
                    }
                });
            }
            Err(msg) => {
                e.add_css_class("error");
                err.set_text(&msg);
                err.set_visible(true);
            }
        }
    });

    let keys = gtk::EventControllerKey::new();
    let esc = cancel.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            esc();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    entry.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |_| cancel());
    entry.add_controller(focus);
    outer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords() {
        assert_eq!(normalize_chord("super+Return").unwrap(), "super + Return");
        assert_eq!(normalize_chord("  Super + shift +h ").unwrap(), "super + shift + h");
        assert!(normalize_chord("").is_err());
        assert!(normalize_chord("Return").is_err());
        assert!(normalize_chord("super +").is_err());
        assert!(normalize_chord("super + shift").is_err());
        assert!(normalize_chord("foo + a").is_err());
        assert!(normalize_chord("super + page up").is_err());
    }
}
