use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene};
use mojave_core::config::{Action, Keybinding};
use mojave_ui::shortcuts::{self, Row};
use mojave_ui::widgets::{button as text_button, caption, empty_state, hbox, kbd, label, section, spacer, vbox};
use mojave_ui::{Ctx, Icon, IconView};

use crate::keys;

const MARGIN: i32 = 24;
const COLUMN_WIDTH: i32 = 320;
const COLUMN_GAP: i32 = 20;

const CSS: &str = "
.mj-shortcuts-head { padding: 8px 10px 8px 14px; border-bottom: 1px solid @mj_border; }
.mj-shortcuts-body { padding: 2px 14px 14px 14px; }
.mj-shortcuts .mj-row { min-height: 24px; padding: 1px 4px 1px 10px; }
.mj-shortcuts .mj-kbd { min-height: 16px; padding: 0 5px; }
";

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

pub fn button(ctx: &Ctx, bar: &gtk::Widget) -> gtk::MenuButton {
    install_css();
    let body = hbox(COLUMN_GAP);
    body.add_css_class("mj-shortcuts-body");
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .child(&body)
        .build();

    let head = hbox(8);
    head.add_css_class("mj-shortcuts-head");
    head.append(&IconView::decorative(Icon::Keyboard, 14).widget);
    head.append(&label("Keyboard shortcuts", &["mj-heading"]));
    head.append(&spacer());
    if ctx.preview {
        head.append(&caption("In the preview, Super is Ctrl."));
    }
    let edit = text_button(None, "Customize…");
    edit.set_valign(gtk::Align::Center);
    head.append(&edit);

    let card = vbox(0);
    card.add_css_class("mj-shortcuts");
    card.append(&head);
    card.append(&scroller);
    let popover = gtk::Popover::builder().child(&card).has_arrow(false).position(gtk::PositionType::Bottom).build();
    popover.add_css_class("mj-bar-popover");

    let button =
        gtk::MenuButton::builder().child(&crate::bar::glyph(Icon::Keyboard, 13, "keys")).popover(&popover).build();
    button.add_css_class("mj-bar-item");
    let tooltip = {
        let button = button.downgrade();
        move |bindings: &[Keybinding]| {
            let Some(button) = button.upgrade() else { return };
            let text = match bindings.iter().find(|kb| kb.action == Action::Shortcuts) {
                Some(kb) => format!("Keyboard shortcuts ({})", shortcuts::chord_label(&kb.chord)),
                None => "Keyboard shortcuts".into(),
            };
            button.set_tooltip_text(Some(&text));
        }
    };
    tooltip(&ctx.config.get().keybindings.0);
    ctx.config.connect_changed(move |c| tooltip(&c.keybindings.0));
    button.update_property(&[gtk::accessible::Property::Label("Keyboard shortcuts")]);

    let (c, p) = (ctx.clone(), popover.downgrade());
    edit.connect_clicked(move |_| {
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
        c.perform(Action::Settings);
    });

    let closers: Rc<RefCell<Vec<gtk::ShortcutTrigger>>> = Rc::default();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (cl, sc, p) = (closers.clone(), scroller.clone(), popover.downgrade());
    keys.connect_key_pressed(move |ctl, key, _, mods| {
        if let Some(ev) = ctl.current_event()
            && cl.borrow().iter().any(|t| t.trigger(&ev, false) == gdk::KeyMatch::Exact)
        {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            return glib::Propagation::Stop;
        }
        if mods
            .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
        {
            return glib::Propagation::Proceed;
        }
        let adj = sc.vadjustment();
        let page = adj.page_size() * 0.9;
        let value = match key {
            gdk::Key::Down | gdk::Key::KP_Down => adj.value() + adj.step_increment().max(40.0),
            gdk::Key::Up | gdk::Key::KP_Up => adj.value() - adj.step_increment().max(40.0),
            gdk::Key::Page_Down => adj.value() + page,
            gdk::Key::Page_Up => adj.value() - page,
            gdk::Key::Home => adj.lower(),
            gdk::Key::End => adj.upper(),
            _ => return glib::Propagation::Proceed,
        };
        adj.set_value(value.clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
        glib::Propagation::Stop
    });
    popover.add_controller(keys);

    let (c, bar) = (ctx.clone(), bar.downgrade());
    button.set_create_popup_func(move |button| {
        let (Some(bar), Some(popover)) = (bar.upgrade(), button.popover()) else { return };
        let bindings = c.config.get().keybindings.0.clone();
        *closers.borrow_mut() = bindings
            .iter()
            .filter(|kb| kb.action == Action::Shortcuts)
            .filter_map(|kb| keys::accel_for(&kb.chord, c.preview))
            .filter_map(|a| gtk::ShortcutTrigger::parse_string(&a))
            .collect();
        let screen = screen_size(&bar, c.preview);
        let columns = ((screen.0 - 2 * MARGIN) / (COLUMN_WIDTH + COLUMN_GAP)).clamp(1, 3) as usize;
        fill(&body, &bindings, c.preview, columns);
        place(&popover, head.upcast_ref(), &scroller, button.upcast_ref(), &bar, screen.1);
        scroller.vadjustment().set_value(0.0);
    });
    button
}

fn screen_size(bar: &gtk::Widget, preview: bool) -> (i32, i32) {
    let size = if preview {
        bar.root().map(|r| (r.upcast_ref::<gtk::Widget>().width(), r.upcast_ref::<gtk::Widget>().height()))
    } else {
        bar.native()
            .and_then(|n| n.surface())
            .and_then(|s| s.display().monitor_at_surface(&s))
            .map(|m| (m.geometry().width(), m.geometry().height()))
    };
    size.unwrap_or((1366, 768))
}

fn column_starts(heights: &[usize], columns: usize) -> Vec<usize> {
    let pack = |cap: usize| {
        let (mut starts, mut acc) = (vec![0], 0);
        for (i, &h) in heights.iter().enumerate() {
            if acc > 0 && acc + h > cap {
                starts.push(i);
                acc = 0;
            }
            acc += h;
        }
        starts
    };
    let (tallest, total) = (heights.iter().copied().max().unwrap_or(0), heights.iter().sum());
    (tallest..=total).map(pack).find(|s| s.len() <= columns).unwrap_or_else(|| vec![0])
}

fn fill(body: &gtk::Box, bindings: &[Keybinding], preview: bool, columns: usize) {
    while let Some(child) = body.first_child() {
        body.remove(&child);
    }
    let groups = shortcuts::overview(bindings);
    if groups.is_empty() {
        body.append(&empty_state(Icon::Keyboard, "No keyboard shortcuts", "Add bindings in Settings › Keyboard."));
        return;
    }
    let heights: Vec<usize> = groups.iter().map(|(_, rows)| rows.len() + 2).collect();
    let mut starts = column_starts(&heights, columns);
    starts.push(groups.len());
    for run in starts.windows(2) {
        let column = vbox(0);
        column.set_width_request(COLUMN_WIDTH);
        column.set_valign(gtk::Align::Start);
        for (group, rows) in &groups[run[0]..run[1]] {
            column.append(&section(group.title()));
            let list = vbox(0);
            list.add_css_class("mj-card");
            for row in rows {
                list.append(&row_widget(row, preview));
            }
            column.append(&list);
        }
        body.append(&column);
    }
}

fn row_widget(row: &Row, preview: bool) -> gtk::Box {
    let line = hbox(12);
    line.add_css_class("mj-row");
    let name = label(&row.label, &[]);
    name.set_hexpand(true);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&name);
    let mut spoken = Vec::with_capacity(row.chords.len());
    for (i, chord) in row.chords.iter().enumerate() {
        if i > 0 {
            line.append(&label("or", &["mj-caption"]));
        }
        let caps = hbox(3);
        caps.set_valign(gtk::Align::Center);
        let chord: Vec<String> =
            chord.iter().cloned().map(|k| if preview { keys::preview_keycap(k) } else { k }).collect();
        for cap in &chord {
            caps.append(&kbd(cap));
        }
        spoken.push(chord.join(" + "));
        line.append(&caps);
    }
    line.update_property(&[gtk::accessible::Property::Label(&format!("{}: {}", row.label, spoken.join(" or ")))]);
    line
}

fn place(
    popover: &gtk::Popover,
    head: &gtk::Widget,
    scroller: &gtk::ScrolledWindow,
    anchor: &gtk::Widget,
    bar: &gtk::Widget,
    screen_h: i32,
) {
    let bar_h = bar.height();
    let head_h = head.measure(gtk::Orientation::Vertical, -1).1;
    let room = (screen_h - bar_h - 2 * MARGIN - head_h).max(160);
    scroller.set_max_content_height(room);
    let height = head_h + scroller.measure(gtk::Orientation::Vertical, -1).1.min(room);
    popover.set_offset(0, ((screen_h - height) / 2 - bar_h).max(MARGIN));
    if let Some(p) = bar.compute_point(anchor, &graphene::Point::new(bar.width() as f32 / 2.0, 0.0)) {
        popover.set_pointing_to(Some(&gdk::Rectangle::new(p.x() as i32, p.y() as i32, 1, bar_h)));
    }
}

#[cfg(test)]
mod tests {
    use super::column_starts;

    #[test]
    fn columns_balance_contiguous_groups() {
        let heights = [9, 10, 4, 10, 5, 6];
        assert_eq!(column_starts(&heights, 1), [0]);
        assert_eq!(column_starts(&heights, 2), [0, 3]);
        assert_eq!(column_starts(&heights, 3), [0, 2, 5]);
        assert_eq!(column_starts(&[3], 3), [0]);
    }
}
