use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::config::Action;
use mojave_core::ipc::Event;
use mojave_core::phase::{AppearanceMode, Phase};
use mojave_core::style::Density;
use mojave_core::system::{BatteryState, LinkKind, WindowInfo, WorkspaceInfo};
use mojave_ui::Sheet;
use mojave_ui::widgets::{Gap, follow_style, hbox, hstack, label};
use mojave_ui::{Ctx, Icon, IconView, appearance, format, widgets::Sparkline};

use crate::switcher::Switcher;
use crate::tray::Tray;
use crate::windows::{FocusFn, WindowList};

pub struct Bar {
    pub widget: gtk::CenterBox,
    ws_box: gtk::Box,
    ws_buttons: RefCell<Vec<gtk::Button>>,
    ws_dots: Cell<bool>,
    focused_ws: Cell<Option<u32>>,
    window_list: Rc<WindowList>,
    windows: RefCell<Vec<WindowInfo>>,
    switcher: Rc<Switcher>,
    origin: Rc<Cell<(i32, i32)>>,
    control: gtk::MenuButton,
    history: gtk::MenuButton,
    shortcuts: gtk::MenuButton,
    ctx: Ctx,
}

pub(crate) fn icon_or_text(icon: &impl IsA<gtk::Widget>, text: &gtk::Label) {
    let text = text.downgrade();
    follow_style(icon.upcast_ref(), move |icon, style| {
        let console = style.metrics().text_first;
        icon.set_visible(!console);
        if let Some(t) = text.upgrade() {
            t.set_visible(console);
        }
    });
}

pub(crate) fn tag(text: &str) -> gtk::Label {
    let l = label(text, &["mj-bar-tag"]);
    l.set_visible(false);
    l
}

pub(crate) fn glyph(icon: Icon, size: i32, text: &str) -> gtk::Box {
    let b = hbox(0);
    b.set_halign(gtk::Align::Center);
    let icon = IconView::new(icon, size).widget;
    let text = tag(text);
    icon_or_text(&icon, &text);
    b.append(&icon);
    b.append(&text);
    b
}

fn status_segment(icon: &IconView, tag_text: &str) -> (gtk::Box, gtk::Label) {
    let b = segment();
    let t = tag(tag_text);
    icon_or_text(&icon.widget, &t);
    b.append(&icon.widget);
    b.append(&t);
    (b, t)
}

fn segment() -> gtk::Box {
    let b = hstack(Gap::Md);
    b.set_valign(gtk::Align::Center);
    b
}

fn num(text: &str) -> gtk::Label {
    label(text, &["mj-num"])
}

fn bar_popover(child: &gtk::Widget) -> gtk::Popover {
    let p = gtk::Popover::builder().child(child).has_arrow(false).build();

    child.set_size_request(child.width_request().max(340), child.height_request().max(440));
    p.add_css_class("mj-bar-popover");
    p.connect_show(|p| {
        let offset = if mojave_ui::widgets::current_metrics().bar_inset > 0 {
            let below = p.parent().and_then(|button| {
                let bar = button.ancestor(gtk::CenterBox::static_type())?;
                let b = button.compute_bounds(&bar)?;
                Some(bar.height() - (b.y() + b.height()).round() as i32)
            });
            10 + below.unwrap_or(0)
        } else {
            4
        };
        p.set_offset(0, offset);
    });
    p.set_offset(0, 4);
    p
}

const SHEET: Sheet = Sheet {
    name: "mojave-shell",
    base: include_str!("style.css"),
    layers: &[
        (UiStyle::Classic, include_str!("styles/classic.css")),
        (UiStyle::Soft, include_str!("styles/soft.css")),
        (UiStyle::Console, include_str!("styles/console.css")),
    ],
};

impl Bar {
    pub fn new(ctx: &Ctx, control_panel: &gtk::Widget, history_panel: &gtk::Widget, focus: FocusFn) -> Rc<Bar> {
        ctx.theme.add_sheet(SHEET);
        let height = ctx.config.get().bar.height as i32;
        let widget = gtk::CenterBox::new();
        widget.add_css_class("mj-statusbar");
        widget.set_height_request(height);
        widget.set_valign(gtk::Align::Start);

        let left = hstack(Gap::Lg);
        let mark = gtk::Button::builder()
            .child(&glyph(Icon::Mojave, 14, "run"))
            .tooltip_text("Launcher")
            .css_classes(["mj-icon-button", "mj-bar-mark", "mj-bar-item"])
            .build();
        mark.update_property(&[gtk::accessible::Property::Label("Open launcher")]);
        let c = ctx.clone();
        mark.connect_clicked(move |_| c.perform(Action::Launcher));
        left.append(&mark);
        let ws_box = hstack(Gap::Xs);
        ws_box.set_valign(gtk::Align::Center);
        ws_box.add_css_class("mj-ws-well");
        left.append(&ws_box);
        let window_list = WindowList::new(focus.clone());
        left.append(&window_list.widget);
        widget.set_start_widget(Some(&left));

        let clock_label = num("");
        let bell = IconView::decorative(Icon::Bell, 13);
        let badge = label("", &["mj-badge"]);
        badge.set_visible(false);
        let clock_box = segment();
        clock_box.append(&clock_label);
        clock_box.append(&bell.widget);
        clock_box.append(&badge);
        let history = gtk::MenuButton::builder().child(&clock_box).popover(&bar_popover(history_panel)).build();
        history.add_css_class("mj-bar-clock");
        history.add_css_class("mj-bar-item");
        history.set_tooltip_text(Some("Notifications"));
        widget.set_center_widget(Some(&history));

        let origin = Rc::new(Cell::new((0, 0)));
        let right = hstack(Gap::Xl);
        right.set_valign(gtk::Align::Center);
        if !ctx.preview {
            let tray = Tray::new(ctx, origin.clone()).widget.clone();
            follow_style(&tray, |w, style| w.set_visible(!style.metrics().text_first));
            right.append(&tray);
        }

        let phase_icon = IconView::decorative(Icon::Adaptive, 13);
        let phase_label = label("", &[]);
        let phase = segment();
        phase.append(&phase_icon.widget);
        phase.append(&phase_label);
        right.append(&phase);

        let (cpu, _) = status_segment(&IconView::new(Icon::Cpu, 13), "cpu");
        cpu.set_tooltip_text(Some("CPU"));
        let spark = Sparkline::new(24, Some(100.0), 12);
        spark.widget.set_content_width(36);
        spark.widget.set_valign(gtk::Align::Center);
        spark.widget.add_css_class("mj-bar-spark");
        follow_style(&spark.widget, |w, style| w.set_visible(!style.metrics().text_first));
        cpu.append(&spark.widget);
        let cpu_label = num("--%");
        cpu_label.set_width_chars(4);
        cpu_label.set_xalign(1.0);
        cpu.append(&cpu_label);
        right.append(&cpu);

        let (mem, _) = status_segment(&IconView::new(Icon::Memory, 13), "mem");
        let mem_label = num("--");
        mem.append(&mem_label);
        right.append(&mem);

        let net_icon = IconView::new(Icon::WifiOff, 13);
        let net_label = label("", &[]);
        net_label.set_max_width_chars(14);
        net_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let (net, net_tag) = status_segment(&net_icon, "net");
        net.append(&net_label);
        right.append(&net);

        let vol_icon = IconView::new(Icon::Volume(2), 13);
        let vol_label = num("");
        let (vol, _) = status_segment(&vol_icon, "vol");
        vol.set_tooltip_text(Some("Volume (scroll to adjust)"));
        vol.append(&vol_label);
        right.append(&vol);

        let bat_icon = IconView::new(Icon::battery(100.0, false), 15);
        let bat_label = num("");
        let (bat, _) = status_segment(&bat_icon, "bat");
        bat.append(&bat_label);
        right.append(&bat);

        let shortcuts = crate::shortcuts::button(ctx, widget.upcast_ref());
        right.append(&shortcuts);

        let control = gtk::MenuButton::builder()
            .child(&glyph(Icon::Sliders, 13, "ctl"))
            .popover(&bar_popover(control_panel))
            .tooltip_text("Control center")
            .build();
        control.add_css_class("mj-bar-item");
        control.update_property(&[gtk::accessible::Property::Label("Control center")]);
        right.append(&control);
        widget.set_end_widget(Some(&right));

        let switcher = Switcher::new(ctx, widget.upcast_ref(), focus);
        let bar = Rc::new(Bar {
            widget,
            ws_box,
            ws_buttons: RefCell::default(),
            ws_dots: Cell::new(false),
            focused_ws: Cell::new(None),
            window_list,
            windows: RefCell::default(),
            switcher,
            origin,
            control,
            history,
            shortcuts,
            ctx: ctx.clone(),
        });

        let c = ctx.clone();
        let tick = move || {
            let now = c.clock.now();
            let cfg = c.config.get();
            let time = now.clock(cfg.bar.show_seconds);
            let text = if cfg.bar.show_date { format!("{}  {time}", now.short_date()) } else { time };
            if clock_label.text() != text {
                clock_label.set_text(&text);
            }
        };
        tick();
        let c = ctx.clone();
        let last = Rc::new(Cell::new(std::time::Instant::now()));
        glib::timeout_add_local(Duration::from_millis(200), move || {
            if c.clock.scale() > 1.0 || last.get().elapsed() >= Duration::from_millis(1000) {
                last.set(std::time::Instant::now());
                tick();
            }
            glib::ControlFlow::Continue
        });

        let c = ctx.clone();
        let last_phase = Rc::new(Cell::new(None::<(Phase, AppearanceMode)>));
        let update_phase = move |look: &mojave_theme::Appearance| {
            let mode = c.config.get().appearance.mode;
            let p = look.state.dominant();
            if last_phase.get() == Some((p, mode)) {
                return;
            }
            last_phase.set(Some((p, mode)));
            phase_icon.set(Icon::for_phase(p));
            phase_label.set_text(p.label());
            let tip = match mode {
                AppearanceMode::Adaptive => {
                    let now = c.clock.now();
                    let (next, at) = appearance::schedule(&c.config.get(), &now).next_change(now.minute_of_day());
                    format!("Adaptive · {next} at {}", format::hhmm(at))
                }
                AppearanceMode::Fixed(p) => format!("Pinned to {p}"),
            };
            phase.set_tooltip_text(Some(&tip));
        };
        update_phase(&ctx.theme.appearance());
        ctx.theme.connect_changed(update_phase);

        for s in ctx.feed.history().iter() {
            spark.push(s.cpu_total);
        }
        ctx.feed.connect_sample(move |s| {
            spark.push(s.cpu_total);
            cpu_label.set_text(&format!("{:.0}%", s.cpu_total));
            if s.cpu_total > 85.0 {
                spark.widget.add_css_class("mj-hot")
            } else {
                spark.widget.remove_css_class("mj-hot")
            }
            mem_label.set_text(&format!("{:.1}G", s.memory_used as f64 / 1024f64.powi(3)));
            mem.set_tooltip_text(Some(&format!(
                "Memory {} of {}",
                format::bytes(s.memory_used),
                format::bytes(s.memory_total)
            )));
            net.set_tooltip_text(Some(&format!("↓ {}   ↑ {}", format::rate(s.net_rx_bps), format::rate(s.net_tx_bps))));
        });

        let c = ctx.clone();
        let apply_status = move |st: &mojave_ui::Status| {
            match &st.network.link {
                Some(l) if l.kind == LinkKind::Wifi => {
                    net_icon.set(Icon::wifi(l.signal.or(Some(100))));
                    net_tag.set_text("wifi");
                    net_label.set_text(&l.name);
                }
                Some(l) => {
                    net_icon.set(Icon::Ethernet);
                    net_tag.set_text("eth");
                    net_label.set_text(&l.interface);
                }
                None => {
                    net_icon.set(Icon::WifiOff);
                    net_tag.set_text("net");
                    net_label.set_text(if st.network.wifi_enabled { "Offline" } else { "Wi-Fi off" });
                }
            }
            vol_icon.set(Icon::volume(st.audio.volume, st.audio.muted));
            vol_label.set_text(&if st.audio.muted {
                "mute".into()
            } else {
                format!("{:.0}%", st.audio.volume * 100.0)
            });
            match &st.battery {
                Some(b) => {
                    bat.set_visible(true);
                    let charging = b.state == BatteryState::Charging;
                    bat_icon.set(Icon::battery(b.percent, charging));
                    bat_label.set_text(&format!("{:.0}%", b.percent));
                    let state = match b.state {
                        BatteryState::Charging => "Charging",
                        BatteryState::Discharging => "On battery",
                        BatteryState::Full => "Full",
                        BatteryState::Unknown if b.ac_online => "On AC",
                        BatteryState::Unknown => "Battery",
                    };
                    let tip = match b.minutes_remaining {
                        Some(m) if charging => format!("{state} · full in {}", format::minutes(m)),
                        Some(m) => format!("{state} · {} left", format::minutes(m)),
                        None => state.to_string(),
                    };
                    bat.set_tooltip_text(Some(&tip));
                    if b.percent <= c.config.get().power.low_battery_percent as f32 && !charging {
                        bat.add_css_class("mj-accent-text")
                    } else {
                        bat.remove_css_class("mj-accent-text")
                    }
                }
                None => bat.set_visible(false),
            }
        };
        apply_status(&ctx.feed.status());
        ctx.feed.connect_status(apply_status);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let c = ctx.clone();
        scroll.connect_scroll(move |_, _, dy| {
            let cur = c.feed.status().audio.volume;
            let next = (cur - dy as f32 * 0.05).clamp(0.0, 1.0);
            let audio = c.platform.audio.clone();
            let feed = c.feed.clone();
            let notifier = c.clone();
            glib::spawn_future_local(async move {
                match gtk::gio::spawn_blocking(move || audio.set_volume(next)).await {
                    Ok(Ok(())) => feed.refresh_status(),
                    Ok(Err(e)) => {
                        notifier.notify("Volume", "Volume unavailable", &e.to_string(), Some("volume"));
                    }
                    Err(_) => {}
                }
            });
            glib::Propagation::Stop
        });
        vol.add_controller(scroll);

        let c = ctx.clone();
        let update_badge = Rc::new(move || {
            let store = c.notifier.store();
            let unread = store.unread();
            badge.set_visible(unread > 0);
            badge.set_text(&unread.to_string());
            bell.set(if store.do_not_disturb { Icon::BellOff } else { Icon::Bell });
        });
        update_badge();
        let ub = update_badge.clone();
        ctx.notifier.connect(move |e: &Event| {
            if matches!(
                e,
                Event::Notification { .. }
                    | Event::NotificationClosed { .. }
                    | Event::NotificationsCleared
                    | Event::DoNotDisturb { .. }
            ) {
                ub();
            }
        });

        let c = ctx.clone();
        bar.history.connect_active_notify(move |b| {
            if !b.is_active() {
                c.notifier.mark_all_read();
                update_badge();
            }
        });

        let w = bar.widget.clone();
        ctx.config.connect_changed(move |cfg| w.set_height_request(cfg.bar.height as i32));

        let weak = Rc::downgrade(&bar);
        follow_style(&bar.widget, move |w, style| {
            let Some(bar) = weak.upgrade() else { return };
            let inset = style.metrics().bar_inset as i32;
            w.set_margin_top(inset);
            w.set_margin_start(inset);
            w.set_margin_end(inset);
            bar.ws_dots.set(style.metrics().density == Density::Comfortable);
            for b in bar.ws_buttons.borrow().iter() {
                bar.style_ws(b);
            }
            bar.window_list.set_text_only(style.metrics().text_first);
            bar.show_windows();
        });
        bar
    }

    fn style_ws(&self, b: &gtk::Button) {
        if let Some(l) = b.child() {
            l.set_visible(!self.ws_dots.get());
        }
    }

    pub fn set_workspaces(&self, ws: &[WorkspaceInfo]) {
        let mut buttons = self.ws_buttons.borrow_mut();
        if buttons.len() != ws.len() {
            for b in buttons.drain(..) {
                self.ws_box.remove(&b);
            }
            for w in ws {
                let b = gtk::Button::builder().label(&w.name).css_classes(["mj-ws", "mj-bar-item"]).build();
                b.set_valign(gtk::Align::Center);
                b.set_tooltip_text(Some(&format!("Workspace {}", w.name)));
                b.update_property(&[gtk::accessible::Property::Label(&format!("Workspace {}", w.name))]);
                let c = self.ctx.clone();
                let n = w.index + 1;
                b.connect_clicked(move |_| c.perform(Action::Workspace(n)));
                self.style_ws(&b);
                self.ws_box.append(&b);
                buttons.push(b);
            }
        }
        for (b, w) in buttons.iter().zip(ws) {
            for (class, on) in [("focused", w.focused), ("occupied", w.occupied), ("urgent", w.urgent)] {
                if on { b.add_css_class(class) } else { b.remove_css_class(class) }
            }
        }
        drop(buttons);
        let focused = ws.iter().find(|w| w.focused).map(|w| w.index);
        if self.focused_ws.replace(focused) != focused {
            self.show_windows();
        }
    }

    pub fn set_windows(&self, windows: Vec<WindowInfo>) {
        *self.windows.borrow_mut() = windows;
        self.show_windows();
    }

    fn show_windows(&self) {
        let all = self.windows.borrow();
        let here: Vec<&WindowInfo> = all.iter().filter(|w| Some(w.desktop) == self.focused_ws.get()).collect();
        self.window_list.set(&here);
    }

    pub fn set_origin(&self, x: i32, y: i32) {
        self.origin.set((x, y));
    }

    pub fn toggle_switcher(&self) {
        self.control.popdown();
        self.history.popdown();
        self.shortcuts.popdown();
        self.switcher.toggle(&self.windows.borrow());
    }

    pub fn toggle_control(&self) {
        self.history.popdown();
        self.shortcuts.popdown();
        self.switcher.popdown();
        if self.control.is_active() { self.control.popdown() } else { self.control.popup() }
    }

    pub fn toggle_history(&self) {
        self.control.popdown();
        self.shortcuts.popdown();
        self.switcher.popdown();
        if self.history.is_active() { self.history.popdown() } else { self.history.popup() }
    }

    pub fn toggle_shortcuts(&self) {
        self.control.popdown();
        self.history.popdown();
        self.switcher.popdown();
        if self.shortcuts.is_active() { self.shortcuts.popdown() } else { self.shortcuts.popup() }
    }

    pub fn popovers(&self) -> Vec<gtk::Popover> {
        let mut v: Vec<gtk::Popover> =
            [&self.control, &self.history, &self.shortcuts].into_iter().filter_map(|b| b.popover()).collect();
        v.push(self.switcher.popover().clone());
        v
    }

    pub fn popdown(&self) {
        self.control.popdown();
        self.history.popdown();
        self.shortcuts.popdown();
        self.switcher.popdown();
    }
}
