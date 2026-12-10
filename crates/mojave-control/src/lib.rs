use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use mojave_core::UiStyle;
use mojave_core::config::{Action, PowerProfile};
use mojave_core::ipc::Event;
use mojave_core::phase::{AppearanceMode, Phase};
use mojave_core::system::{
    BatteryInfo, BatteryState, LinkKind, MIN_BRIGHTNESS, NetworkState, WifiNetwork, WifiSecurity,
};
use mojave_platform::{PlatformError, SessionAction};
use mojave_ui::standalone::AppSpec;
use mojave_ui::widgets::{
    Segmented, SliderRow, ToggleTile, caption, follow_style, hbox, icon_button, icon_button_text, label, section,
    spacer, toolbar, vbox,
};
use mojave_ui::{Ctx, Icon, IconView, Status, appearance, format};

pub const APP: AppSpec =
    AppSpec { name: "mojave-control", id: "org.mojave.Control", title: "Quick Settings", width: 340, height: 560 };

const WRITE_INTERVAL: Duration = Duration::from_millis(80);
const TRANSITION_MS: u32 = 140;

fn transition_ms(style: UiStyle) -> u32 {
    match style {
        UiStyle::Modern => TRANSITION_MS,
        UiStyle::Soft => 180,
        UiStyle::Classic | UiStyle::Console => 0,
    }
}

fn follow_motion(r: &gtk::Revealer) {
    follow_style(r, |r, s| r.set_transition_duration(transition_ms(s)));
}

const NOTIFY_APP: &str = "Quick Settings";

const MODES: [AppearanceMode; 5] = [
    AppearanceMode::Adaptive,
    AppearanceMode::Fixed(Phase::Dawn),
    AppearanceMode::Fixed(Phase::Daylight),
    AppearanceMode::Fixed(Phase::Dusk),
    AppearanceMode::Fixed(Phase::Night),
];
const TIME_SCALES: [f64; 3] = [1.0, 60.0, 600.0];
const SESSION: [(SessionAction, Icon, &str); 5] = [
    (SessionAction::Lock, Icon::Lock, "lock"),
    (SessionAction::Suspend, Icon::Sleep, "sleep"),
    (SessionAction::Logout, Icon::Logout, "log out"),
    (SessionAction::Reboot, Icon::Restart, "restart"),
    (SessionAction::PowerOff, Icon::Power, "off"),
];

const CSS: &str = "
.mj-control .mj-section { margin: 4px 0 0 2px; }
.mj-control-footer {
  min-height: 32px;
  padding: 0 6px 0 10px;
  background-color: @mj_surface;
  border-top: 1px solid @mj_border;
}
.mj-control-error {
  padding: 4px 4px 4px 8px;
  border: 1px solid @mj_accent;
  border-radius: 5px;
  background-color: @mj_sunken;
}
.mj-control-error .mj-warn { color: @mj_accent; }
window.mojave button.mj-control-disclosure { min-height: 22px; padding: 0 4px 0 2px; }
.mj-control-nets > row { min-height: 26px; padding: 0 8px; }
.mj-control-nets .mj-check { color: @mj_accent; }
window.mojave .mj-control-nets button.mj-icon-button { min-width: 20px; min-height: 20px; }
";

const LAYERS: mojave_ui::theme::StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

fn install_css(ctx: &Ctx) {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    ctx.theme.add_style_layers(LAYERS);
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

fn spawn<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        if let Ok(v) = gio::spawn_blocking(job).await {
            done(v);
        }
    });
}

#[derive(Clone)]
struct ErrorLine {
    revealer: gtk::Revealer,
    text: gtk::Label,
    source: Rc<RefCell<&'static str>>,
}

impl ErrorLine {
    fn new() -> Self {
        let row = hbox(6);
        row.add_css_class("mj-control-error");
        let warn = IconView::decorative(Icon::Warning, 14);
        warn.widget.add_css_class("mj-warn");
        warn.widget.set_valign(gtk::Align::Start);
        row.append(&warn.widget);
        let text = caption("");
        text.set_hexpand(true);
        text.set_selectable(true);
        row.append(&text);
        let close = icon_button(Icon::Close, "Dismiss");
        close.set_valign(gtk::Align::Start);
        row.append(&close);
        let revealer =
            gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideDown).child(&row).build();
        follow_motion(&revealer);
        let this = Self { revealer, text, source: Rc::new(RefCell::new("")) };
        let r = this.revealer.clone();
        close.connect_clicked(move |_| r.set_reveal_child(false));
        this
    }

    fn show(&self, source: &'static str, e: &PlatformError) {
        *self.source.borrow_mut() = source;
        self.text.set_text(&format!("{source}: {e}"));
        self.revealer.set_reveal_child(true);
    }

    fn clear(&self, source: &'static str) {
        if *self.source.borrow() == source {
            self.revealer.set_reveal_child(false);
        }
    }
}

type Write = Arc<dyn Fn(f32) -> mojave_platform::Result<()> + Send + Sync>;

struct Throttle {
    pending: Cell<Option<f32>>,
    busy: Cell<bool>,
    write: Write,
    done: Box<dyn Fn(mojave_platform::Result<()>)>,
}

impl Throttle {
    fn new(write: Write, done: impl Fn(mojave_platform::Result<()>) + 'static) -> Rc<Self> {
        Rc::new(Self { pending: Cell::new(None), busy: Cell::new(false), write, done: Box::new(done) })
    }

    fn busy(&self) -> bool {
        self.busy.get()
    }

    fn set(self: &Rc<Self>, v: f32) {
        self.pending.set(Some(v));
        if !self.busy.replace(true) {
            self.schedule();
        }
    }

    fn schedule(self: &Rc<Self>) {
        let this = self.clone();
        glib::timeout_add_local_once(WRITE_INTERVAL, move || {
            let Some(v) = this.pending.take() else {
                this.busy.set(false);
                return;
            };
            let write = this.write.clone();
            spawn(
                move || write(v),
                move |res| {
                    if res.is_ok() && this.pending.get().is_some() {
                        this.schedule();
                        return;
                    }
                    this.pending.set(None);
                    this.busy.set(false);
                    (this.done)(res);
                },
            );
        });
    }
}

#[derive(Clone)]
struct Outputs {
    row: gtk::Box,
    list: gtk::DropDown,
    names: gtk::StringList,
    ids: Rc<RefCell<Vec<String>>>,
    updating: Rc<Cell<bool>>,
}

impl Outputs {
    fn new(ctx: &Ctx, err: &ErrorLine) -> Self {
        let row = hbox(8);
        row.set_visible(false);
        row.append(&label("Output", &["mj-dim"]));
        let names = gtk::StringList::new(&[]);
        let list = gtk::DropDown::builder()
            .model(&names)
            .factory(&name_factory(true))
            .list_factory(&name_factory(false))
            .hexpand(true)
            .tooltip_text("Apps that are already playing move over when they next start playback.")
            .build();
        list.update_property(&[gtk::accessible::Property::Label("Sound output")]);
        row.append(&list);
        let this = Self { row, list, names, ids: Rc::default(), updating: Rc::default() };
        let (ctx, err, outputs) = (ctx.clone(), err.clone(), this.clone());
        this.list.connect_selected_notify(move |list| {
            if outputs.updating.get() {
                return;
            }
            let Some(id) = outputs.ids.borrow().get(list.selected() as usize).cloned() else { return };
            let audio = ctx.platform.audio.clone();
            let (ctx, err, outputs) = (ctx.clone(), err.clone(), outputs.clone());
            list.set_sensitive(false);
            spawn(
                move || audio.set_output(&id),
                move |res| {
                    outputs.list.set_sensitive(true);
                    match res {
                        Ok(()) => err.clear("Output"),
                        Err(e) => err.show("Output", &e),
                    }
                    outputs.reload(&ctx);
                    ctx.feed.refresh_status();
                },
            );
        });
        this
    }

    fn reload(&self, ctx: &Ctx) {
        let audio = ctx.platform.audio.clone();
        let this = self.clone();
        spawn(
            move || audio.outputs(),
            move |res| {
                let outputs = res.unwrap_or_default();
                this.row.set_visible(outputs.len() > 1);
                this.updating.set(true);
                let names: Vec<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
                this.names.splice(0, this.names.n_items(), &names);
                this.list.set_selected(
                    outputs.iter().position(|o| o.default).map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
                );
                this.updating.set(false);
                *this.ids.borrow_mut() = outputs.into_iter().map(|o| o.id).collect();
            },
        );
    }
}

fn name_factory(ellipsize: bool) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let l = label("", &[]);
        if ellipsize {
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        item.downcast_ref::<gtk::ListItem>().expect("list item").set_child(Some(&l));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
        if let (Some(l), Some(s)) =
            (item.child().and_downcast::<gtk::Label>(), item.item().and_downcast::<gtk::StringObject>())
        {
            l.set_text(&s.string());
        }
    });
    factory
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css(ctx);
    let root = vbox(0);
    root.add_css_class("mj-control");
    root.set_hexpand(true);
    root.set_vexpand(true);
    let err = ErrorLine::new();

    let header = toolbar();
    header.add_css_class("mj-control-head");
    let date = label("", &["mj-heading"]);
    let title = label("Control center", &["mj-heading"]);
    header.append(&date);
    header.append(&title);
    header.append(&spacer());
    let batt_icon = IconView::decorative(Icon::battery(100.0, false), 14);
    let batt = label("", &["mj-num", "mj-dim"]);
    header.append(&batt_icon.widget);
    header.append(&batt);
    root.append(&header);
    let d = date.downgrade();
    follow_style(&title, move |title, style| {
        let strip = matches!(style, UiStyle::Classic | UiStyle::Console);
        title.set_visible(strip);
        if let Some(d) = d.upgrade() {
            d.set_visible(!strip);
        }
    });

    let body = vbox(8);
    body.append(&err.revealer);

    let grid = gtk::Grid::builder().column_spacing(6).row_spacing(6).column_homogeneous(true).build();
    let wifi = ToggleTile::new(Icon::WifiOff, "Wi-Fi");
    let dnd = ToggleTile::new(Icon::Bell, "Do Not Disturb");
    let mute = ToggleTile::new(Icon::Volume(3), "Mute");
    let adaptive = ToggleTile::new(Icon::Adaptive, "Adaptive");
    let tiles = [wifi.button.clone(), dnd.button.clone(), mute.button.clone(), adaptive.button.clone()];
    follow_style(&grid, move |grid, style| {
        let columns = if style == UiStyle::Console { 1 } else { 2 };
        for (i, t) in tiles.iter().enumerate() {
            if t.parent().is_some() {
                grid.remove(t);
            }
            grid.attach(t, (i % columns) as i32, (i / columns) as i32, 1, 1);
        }
        let gap = match style {
            UiStyle::Soft => 8,
            UiStyle::Console => 0,
            _ => 6,
        };
        grid.set_row_spacing(gap);
        grid.set_column_spacing(gap);
    });
    body.append(&grid);
    follow_style(&body, |body, style| {
        let (top, side, bottom, spacing) = match style {
            UiStyle::Modern => (8, 10, 10, 8),
            UiStyle::Classic => (8, 8, 8, 8),
            UiStyle::Soft => (14, 14, 14, 12),
            UiStyle::Console => (4, 8, 6, 4),
        };
        body.set_margin_top(top);
        body.set_margin_bottom(bottom);
        body.set_margin_start(side);
        body.set_margin_end(side);
        body.set_spacing(spacing);
    });

    let volume = SliderRow::new(Icon::Volume(3), "Volume");
    let brightness = SliderRow::new(Icon::Brightness, "Brightness");
    brightness.scale.set_range(f64::from(MIN_BRIGHTNESS), 1.0);
    brightness.widget.set_visible(false);
    let outputs = Outputs::new(ctx, &err);
    let sliders = vbox(2);
    sliders.append(&volume.widget);
    sliders.append(&outputs.row);
    sliders.append(&brightness.widget);
    body.append(&sliders);

    body.append(&section("Appearance"));
    let look = Segmented::new(&[
        (Some(Icon::Adaptive), ""),
        (Some(Icon::Dawn), ""),
        (Some(Icon::Daylight), ""),
        (Some(Icon::Dusk), ""),
        (Some(Icon::Night), ""),
    ]);
    look.set_tooltips(&["Adaptive: follow the sun", "Pin Dawn", "Pin Daylight", "Pin Dusk", "Pin Night"]);
    body.append(&look.widget);

    body.append(&section("Power profile"));
    let profiles: Vec<(Option<Icon>, &str)> = PowerProfile::ALL.iter().map(|p| (None, p.label())).collect();
    let power = Segmented::new(&profiles);
    body.append(&power.widget);

    let nets = Networks::new(ctx, &err);
    body.append(&nets.widget);

    let lapse = ctx.preview.then(|| TimeLapse::new(ctx));
    if let Some(l) = &lapse {
        body.append(&l.widget);
    }

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .vexpand(true)
        .child(&body)
        .build();
    root.append(&scroll);
    root.append(&session_bar(ctx, &err, &root));
    let keys = label("↑↓ move  space toggle  esc close", &["mj-control-keys"]);
    keys.set_xalign(0.0);
    follow_style(&keys, |k, style| k.set_visible(style == UiStyle::Console));
    root.append(&keys);

    let power_pending = Rc::new(Cell::new(false));
    let vol_write = {
        let audio = ctx.platform.audio.clone();
        let (ctx, err, volume) = (ctx.clone(), err.clone(), volume.clone());
        Throttle::new(Arc::new(move |v| audio.set_volume(v)), move |res| match res {
            Ok(()) => {
                err.clear("Volume");
                ctx.feed.refresh_status();
            }
            Err(e) => {
                err.show("Volume", &e);
                volume.set_value(f64::from(ctx.feed.status().audio.volume));
            }
        })
    };
    let bright_write = {
        let display = ctx.platform.display.clone();
        let (ctx, err, brightness) = (ctx.clone(), err.clone(), brightness.clone());
        Throttle::new(Arc::new(move |v| display.set_brightness(v)), move |res| match res {
            Ok(()) => {
                err.clear("Brightness");
                ctx.feed.refresh_status();
            }
            Err(e) => {
                err.show("Brightness", &e);
                if let Some(b) = ctx.feed.status().brightness {
                    brightness.set_value(f64::from(b));
                }
            }
        })
    };

    let apply_status: Rc<dyn Fn(&Status)> = {
        let (wifi, mute, volume, brightness, power) =
            (wifi.clone(), mute.clone(), volume.clone(), brightness.clone(), power.clone());
        let (vol_write, bright_write, power_pending) = (vol_write.clone(), bright_write.clone(), power_pending.clone());
        let (batt, batt_icon, nets, outputs) = (batt.clone(), batt_icon.clone(), nets.clone(), outputs.clone());
        let (ctx, wifi_was, device_was) = (ctx.clone(), Cell::new(None), RefCell::new(None));
        Rc::new(move |s: &Status| {
            match &s.battery {
                Some(b) => {
                    batt_icon.widget.set_visible(true);
                    batt_icon.set(Icon::battery(b.percent, b.state == BatteryState::Charging));
                    batt.set_text(&battery_text(b));
                }
                None => {
                    batt_icon.widget.set_visible(false);
                    batt.set_text("No battery");
                }
            }

            let n = &s.network;
            wifi.set_active(n.wifi_enabled);
            wifi.icon.set(wifi_icon(n));
            wifi.status.set_text(&wifi_status(n));
            if wifi_was.replace(Some(n.wifi_enabled)).is_some_and(|was| was != n.wifi_enabled) {
                nets.rescan_if_open();
            }

            let a = &s.audio;
            mute.set_active(a.muted);
            mute.icon.set(Icon::volume(a.volume, a.muted));
            mute.status.set_text(if a.muted {
                "Muted"
            } else if a.device.is_empty() {
                "Output on"
            } else {
                &a.device
            });
            volume.icon.set(Icon::volume(a.volume, a.muted));
            if device_was.borrow().as_ref() != Some(&a.device) {
                *device_was.borrow_mut() = Some(a.device.clone());
                outputs.reload(&ctx);
            }
            if !vol_write.busy() {
                volume.set_value(f64::from(a.volume));
            }

            brightness.widget.set_visible(s.brightness.is_some());
            if let Some(b) = s.brightness
                && !bright_write.busy()
            {
                brightness.set_value(f64::from(b));
            }

            if !power_pending.get()
                && let Some(i) = PowerProfile::ALL.iter().position(|p| *p == s.profile)
            {
                power.set_selected(i);
            }
        })
    };
    apply_status(&ctx.feed.status());
    {
        let apply = apply_status.clone();
        ctx.feed.connect_status(move |s| apply(s));
    }

    let apply_mode: Rc<dyn Fn()> = {
        let (ctx, adaptive, look) = (ctx.clone(), adaptive.clone(), look.clone());
        Rc::new(move || {
            let mode = ctx.config.get().appearance.mode;
            adaptive.set_active(mode == AppearanceMode::Adaptive);
            adaptive.status.set_text(&match mode {
                AppearanceMode::Adaptive => format!("Auto · {}", current_phase(&ctx)),
                AppearanceMode::Fixed(p) => format!("Pinned · {p}"),
            });
            if let Some(i) = MODES.iter().position(|m| *m == mode) {
                look.set_selected(i);
            }
        })
    };
    apply_mode();

    let apply_dnd = {
        let dnd = dnd.clone();
        move |on: bool| {
            dnd.set_active(on);
            dnd.icon.set(if on { Icon::BellOff } else { Icon::Bell });
            dnd.status.set_text(if on { "Popups held" } else { "Popups on" });
        }
    };
    apply_dnd(ctx.notifier.store().do_not_disturb);
    {
        let apply = apply_dnd.clone();
        ctx.notifier.connect(move |e| {
            if let Event::DoNotDisturb { enabled } = e {
                apply(*enabled);
            }
        });
    }

    {
        let (ctx2, apply_mode) = (ctx.clone(), apply_mode.clone());
        let cfg_dnd = Cell::new(ctx.config.get().notifications.do_not_disturb);
        ctx.config.connect_changed(move |cfg| {
            apply_mode();
            let on = cfg.notifications.do_not_disturb;
            if cfg_dnd.replace(on) != on {
                ctx2.notifier.set_dnd(on);
            }
        });
    }
    {
        let (root, adaptive, ctx2) = (root.clone(), adaptive.clone(), ctx.clone());
        ctx.theme.connect_changed(move |_| {
            if root.is_mapped() && ctx2.config.get().appearance.mode == AppearanceMode::Adaptive {
                adaptive.status.set_text(&format!("Auto · {}", current_phase(&ctx2)));
            }
        });
    }

    {
        let (ctx, err, wifi2, apply) = (ctx.clone(), err.clone(), wifi.clone(), apply_status.clone());
        wifi.connect_toggled(move |on| {
            let net = ctx.platform.network.clone();
            let (ctx, err, apply) = (ctx.clone(), err.clone(), apply.clone());
            wifi2.button.set_sensitive(false);
            let tile = wifi2.clone();
            spawn(
                move || net.set_wifi_enabled(on),
                move |res| {
                    tile.button.set_sensitive(true);
                    match res {
                        Ok(()) => err.clear("Wi-Fi"),
                        Err(e) => {
                            err.show("Wi-Fi", &e);
                            apply(&ctx.feed.status());
                        }
                    }
                    ctx.feed.refresh_status();
                },
            );
        });
    }
    {
        let ctx = ctx.clone();
        dnd.connect_toggled(move |on| {
            ctx.notifier.set_dnd(on);
            ctx.config.update(|c| c.notifications.do_not_disturb = on);
        });
    }
    {
        let (ctx, err, apply) = (ctx.clone(), err.clone(), apply_status.clone());
        mute.connect_toggled(move |on| {
            let audio = ctx.platform.audio.clone();
            let (ctx, err, apply) = (ctx.clone(), err.clone(), apply.clone());
            spawn(
                move || audio.set_muted(on),
                move |res| {
                    match res {
                        Ok(()) => err.clear("Mute"),
                        Err(e) => {
                            err.show("Mute", &e);
                            apply(&ctx.feed.status());
                        }
                    }
                    ctx.feed.refresh_status();
                },
            );
        });
    }
    {
        let ctx = ctx.clone();
        adaptive.connect_toggled(move |on| {
            let mode = if on { AppearanceMode::Adaptive } else { AppearanceMode::Fixed(current_phase(&ctx)) };
            ctx.config.update(|c| c.appearance.mode = mode);
        });
    }
    {
        let ctx = ctx.clone();
        look.connect_selected(move |i| ctx.config.update(|c| c.appearance.mode = MODES[i]));
    }
    {
        let w = vol_write.clone();
        let icon = volume.icon.clone();
        let ctx = ctx.clone();
        volume.connect_changed(move |v| {
            icon.set(Icon::volume(v as f32, ctx.feed.status().audio.muted));
            w.set(v as f32);
        });
    }
    {
        let w = bright_write.clone();
        brightness.connect_changed(move |v| w.set(v as f32));
    }
    {
        let (ctx, err, power2) = (ctx.clone(), err.clone(), power.clone());
        power.connect_selected(move |i| {
            let profile = PowerProfile::ALL[i];
            let p = ctx.platform.power.clone();
            let (ctx, err, seg, pending) = (ctx.clone(), err.clone(), power2.clone(), power_pending.clone());
            pending.set(true);
            spawn(
                move || p.set_profile(profile),
                move |res| {
                    pending.set(false);
                    match res {
                        Ok(()) => {
                            err.clear("Power profile");
                            ctx.config.update(|c| c.power.profile = profile);
                        }
                        Err(e) => {
                            err.show("Power profile", &e);
                            let cur = ctx.feed.status().profile;
                            if let Some(i) = PowerProfile::ALL.iter().position(|p| *p == cur) {
                                seg.set_selected(i);
                            }
                        }
                    }
                    ctx.feed.refresh_status();
                },
            );
        });
    }

    {
        let (ctx, date, apply_mode, outputs) = (ctx.clone(), date.clone(), apply_mode.clone(), outputs.clone());
        root.connect_map(move |_| {
            date.set_text(&ctx.clock.now().short_date());
            apply_mode();
            outputs.reload(&ctx);
            ctx.feed.refresh_status();
        });
    }
    if let Some(l) = lapse {
        l.bind(&root);
    }

    root.upcast()
}

fn current_phase(ctx: &Ctx) -> Phase {
    let now = ctx.clock.now();
    appearance::schedule(&ctx.config.get(), &now).state_at(now.minute_of_day()).dominant()
}

fn wifi_icon(n: &NetworkState) -> Icon {
    if !n.wifi_enabled {
        return Icon::WifiOff;
    }
    match &n.link {
        Some(l) if l.kind == LinkKind::Wifi => Icon::wifi(Some(l.signal.unwrap_or(100))),
        _ => Icon::Wifi(0),
    }
}

fn wifi_status(n: &NetworkState) -> String {
    if !n.wifi_enabled {
        return "Off".into();
    }
    match &n.link {
        Some(l) if l.kind == LinkKind::Wifi => l.name.clone(),
        _ => "Not connected".into(),
    }
}

fn battery_text(b: &BatteryInfo) -> String {
    let pct = format!("{:.0}%", b.percent);
    match (b.state, b.minutes_remaining) {
        (BatteryState::Discharging, Some(m)) => format!("{pct} · {} left", format::minutes(m)),
        (BatteryState::Discharging, None) => format!("{pct} · On battery"),
        (BatteryState::Charging, Some(m)) => format!("{pct} · {} to full", format::minutes(m)),
        (BatteryState::Charging, None) => format!("{pct} · Charging"),
        (BatteryState::Full, _) => format!("{pct} · Full"),
        (BatteryState::Unknown, _) if b.ac_online => format!("{pct} · On AC"),
        (BatteryState::Unknown, _) => pct,
    }
}

#[derive(Clone)]
struct Networks {
    widget: gtk::Box,
    inner: Rc<NetworksInner>,
}

struct NetworksInner {
    ctx: Ctx,
    err: ErrorLine,
    revealer: gtk::Revealer,
    list: gtk::ListBox,
    note: gtk::Label,
    found: RefCell<Vec<WifiNetwork>>,
    prompt: RefCell<Option<Prompt>>,
    scanning: Cell<bool>,
}

impl Networks {
    fn new(ctx: &Ctx, err: &ErrorLine) -> Self {
        let widget = vbox(4);
        let head = hbox(2);
        let chevron = IconView::decorative(Icon::ChevronRight, 12);
        let title = hbox(4);
        title.append(&chevron.widget);
        title.append(&label("Wi-Fi networks", &["mj-section"]));
        let toggle =
            gtk::Button::builder().child(&title).css_classes(["flat", "mj-control-disclosure"]).hexpand(true).build();
        let refresh = icon_button(Icon::Refresh, "Scan again");
        refresh.set_visible(false);
        head.append(&toggle);
        head.append(&refresh);
        widget.append(&head);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["mj-card", "mj-control-nets"])
            .build();
        list.set_visible(false);
        let note = caption("");
        note.set_margin_start(2);
        let content = vbox(4);
        content.append(&list);
        content.append(&note);
        let revealer =
            gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideDown).child(&content).build();
        follow_motion(&revealer);
        widget.append(&revealer);

        let inner = Rc::new(NetworksInner {
            ctx: ctx.clone(),
            err: err.clone(),
            revealer,
            list,
            note,
            found: RefCell::default(),
            prompt: RefCell::default(),
            scanning: Cell::new(false),
        });
        let this = Self { widget, inner };

        let (t, r) = (this.clone(), refresh.clone());
        toggle.connect_clicked(move |_| {
            let open = !t.inner.revealer.reveals_child();
            t.inner.revealer.set_reveal_child(open);
            chevron.set(if open { Icon::ChevronDown } else { Icon::ChevronRight });
            r.set_visible(open);
            if open {
                t.scan();
            }
        });
        let t = this.clone();
        refresh.connect_clicked(move |_| t.scan());
        let t = this.clone();
        this.inner.list.connect_row_activated(move |_, row| {
            let net = t.inner.found.borrow().get(row.index() as usize).cloned();
            let prompting = |n: &WifiNetwork| t.inner.prompt.borrow().as_ref().is_some_and(|p| p.ssid == n.ssid);
            match net.filter(|n| !n.connected) {
                Some(n) if needs_password(&n) || prompting(&n) => t.open_prompt(&n.ssid, row, None),
                Some(n) => t.join(n),
                None => {}
            }
        });
        this
    }

    fn rescan_if_open(&self) {
        if self.inner.revealer.reveals_child() {
            self.scan();
        }
    }

    fn scan(&self) {
        let s = &self.inner;
        if s.scanning.replace(true) {
            return;
        }
        s.note.set_text("Scanning…");
        s.note.set_visible(true);
        let net = s.ctx.platform.network.clone();
        let this = self.clone();
        spawn(move || net.scan(), move |found| this.show(found));
    }

    fn show(&self, mut found: Vec<WifiNetwork>) {
        let s = &self.inner;
        s.scanning.set(false);
        found.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
        let keep = s.prompt.borrow().clone();
        if let Some(p) = &keep {
            p.detach();
            if !found.iter().any(|n| n.ssid == p.ssid && n.security.needs_password()) {
                s.prompt.take();
            }
        }
        s.list.remove_all();
        for n in &found {
            let line = hbox(8);
            let mark = label(if n.connected { "*" } else { " " }, &["mj-net-mark"]);
            follow_style(&mark, |m, style| m.set_visible(style == UiStyle::Console));
            line.append(&mark);
            line.append(&IconView::decorative(Icon::wifi(Some(n.signal)), 14).widget);
            let name = label(&n.ssid, &[]);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            line.append(&name);
            let caption = security_caption(n.security);
            if let Some(c) = caption {
                line.append(&label(c, &["mj-caption"]));
            }
            let change = (n.saved && n.security.needs_password()).then(|| icon_button(Icon::Lock, "Change password"));
            let forget = n.saved.then(|| icon_button(Icon::Trash, "Forget network"));
            for b in change.iter().chain(&forget) {
                line.append(b);
            }
            if n.connected {
                let check = IconView::decorative(Icon::Check, 12);
                check.widget.add_css_class("mj-check");
                line.append(&check.widget);
            }
            let row = vbox(0);
            row.append(&line);
            if let Some(p) = s.prompt.borrow().as_ref().filter(|p| p.ssid == n.ssid) {
                row.append(&p.form);
            }
            let r = gtk::ListBoxRow::builder().child(&row).activatable(!n.connected).build();
            r.update_property(&[gtk::accessible::Property::Label(&format!(
                "{}{}{}",
                n.ssid,
                caption.map(|c| format!(", {c}")).unwrap_or_default(),
                if n.connected { ", connected" } else { "" }
            ))]);
            if let Some(b) = change {
                let (t, ssid, r) = (self.clone(), n.ssid.clone(), r.clone());
                b.connect_clicked(move |_| {
                    t.open_prompt(&ssid, &r, Some(&format!("Enter the new password for {ssid}.")))
                });
            }
            if let Some(b) = forget {
                let (t, ssid) = (self.clone(), n.ssid.clone());
                b.connect_clicked(move |_| t.forget(ssid.clone()));
            }
            s.list.append(&r);
        }
        s.list.set_visible(!found.is_empty());
        let enabled = s.ctx.feed.status().network.wifi_enabled;
        let note = match (found.is_empty(), enabled) {
            (true, false) => "Wi-Fi is off. Turn it on to see networks.",
            (true, true) => "No networks found. Scan again in a moment.",
            (false, _) => "",
        };
        s.note.set_text(note);
        s.note.set_visible(!note.is_empty());
        *s.found.borrow_mut() = found;
    }

    fn join(&self, n: WifiNetwork) {
        let s = &self.inner;
        s.note.set_text(&format!("Joining {}…", n.ssid));
        s.note.set_visible(true);
        let net = s.ctx.platform.network.clone();
        let ssid = n.ssid.clone();
        let this = self.clone();
        spawn(
            move || net.connect(&ssid, None),
            move |res| {
                let s = &this.inner;
                s.note.set_visible(false);
                match res {
                    Ok(()) => {
                        s.err.clear("Join network");
                        s.ctx.feed.refresh_status();
                        this.scan();
                    }
                    Err(e) => match this.row(&n.ssid).filter(|_| n.security.needs_password()) {
                        Some(row) => {
                            s.err.clear("Join network");
                            let note = format!("Wrong password? Enter the current password for {}.", n.ssid);
                            this.open_prompt(&n.ssid, &row, Some(&note));
                        }
                        None => s.err.show("Join network", &e),
                    },
                }
            },
        );
    }

    fn forget(&self, ssid: String) {
        let net = self.inner.ctx.platform.network.clone();
        let this = self.clone();
        spawn(
            move || net.forget(&ssid).map(|()| ssid),
            move |res| {
                let s = &this.inner;
                match res {
                    Ok(ssid) => {
                        s.err.clear("Forget network");
                        if s.prompt.borrow().as_ref().is_some_and(|p| p.ssid == ssid) {
                            this.close_prompt();
                        }
                        s.ctx.feed.refresh_status();
                        this.scan();
                    }
                    Err(e) => s.err.show("Forget network", &e),
                }
            },
        );
    }

    fn row(&self, ssid: &str) -> Option<gtk::ListBoxRow> {
        let i = self.inner.found.borrow().iter().position(|n| n.ssid == ssid)?;
        self.inner.list.row_at_index(i as i32)
    }

    fn close_prompt(&self) {
        if let Some(p) = self.inner.prompt.take() {
            p.entry.set_text("");
            p.detach();
        }
    }

    fn open_prompt(&self, ssid: &str, row: &gtk::ListBoxRow, note: Option<&str>) {
        let current = self.inner.prompt.borrow().clone();
        if let Some(p) = current {
            if !p.entry.is_sensitive() {
                return;
            }
            if p.ssid == ssid {
                if note.is_some() {
                    p.set_note(note);
                }
                p.entry.grab_focus();
                return;
            }
            self.close_prompt();
        }
        let Some(holder) = row.child().and_downcast::<gtk::Box>() else { return };
        let p = Prompt::new(ssid);
        p.set_note(note);
        let t = self.clone();
        p.entry.connect_activate(move |_| t.submit());
        let t = self.clone();
        p.connect.connect_clicked(move |_| t.submit());
        let t = self.clone();
        p.cancel.connect_clicked(move |_| t.close_prompt());
        holder.append(&p.form);
        p.entry.grab_focus();
        *self.inner.prompt.borrow_mut() = Some(p);
    }

    fn submit(&self) {
        let Some(p) = self.inner.prompt.borrow().clone() else { return };
        let pw = p.entry.text().to_string();
        if pw.is_empty() || !p.entry.is_sensitive() {
            return;
        }
        p.set_busy(true);
        let net = self.inner.ctx.platform.network.clone();
        let ssid = p.ssid.clone();
        let this = self.clone();
        spawn(
            move || net.connect(&ssid, Some(&pw)),
            move |res| {
                let s = &this.inner;
                p.set_busy(false);
                match res {
                    Ok(()) => {
                        s.err.clear("Join network");
                        let current = s.prompt.borrow().as_ref().is_some_and(|c| c.form == p.form);
                        if current {
                            this.close_prompt();
                        } else {
                            p.entry.set_text("");
                        }
                        s.ctx.feed.refresh_status();
                        this.scan();
                    }
                    Err(e) => {
                        p.error.set_text(&e.to_string());
                        p.error.set_visible(true);
                        p.entry.grab_focus();
                    }
                }
            },
        );
    }
}

fn needs_password(n: &WifiNetwork) -> bool {
    n.security.needs_password() && !n.saved && !n.connected
}

fn security_caption(security: WifiSecurity) -> Option<&'static str> {
    match security {
        WifiSecurity::Psk | WifiSecurity::Sae | WifiSecurity::PskSae => Some("Secured"),
        WifiSecurity::Wep => Some("WEP"),
        WifiSecurity::Enterprise => Some("Enterprise"),
        WifiSecurity::Open | WifiSecurity::Owe => None,
    }
}

#[derive(Clone)]
struct Prompt {
    ssid: String,
    form: gtk::Box,
    note: gtk::Label,
    entry: gtk::PasswordEntry,
    spinner: gtk::Spinner,
    connect: gtk::Button,
    cancel: gtk::Button,
    error: gtk::Label,
}

impl Prompt {
    fn new(ssid: &str) -> Self {
        let form = vbox(6);
        form.set_margin_top(6);
        let entry =
            gtk::PasswordEntry::builder().show_peek_icon(true).placeholder_text("Password").hexpand(true).build();
        entry.update_property(&[gtk::accessible::Property::Label(&format!("Password for {ssid}"))]);
        let spinner = gtk::Spinner::new();
        spinner.set_visible(false);
        let connect = gtk::Button::builder().label("Connect").css_classes(["suggested-action"]).build();
        let cancel = gtk::Button::builder().label("Cancel").build();
        let error = caption("");
        error.add_css_class("mj-error");
        error.set_wrap(true);
        error.set_xalign(0.0);
        error.set_visible(false);
        let buttons = hbox(6);
        buttons.append(&spinner);
        buttons.append(&spacer());
        buttons.append(&cancel);
        buttons.append(&connect);
        let note = caption("");
        note.set_wrap(true);
        note.set_xalign(0.0);
        note.set_visible(false);
        form.append(&note);
        form.append(&entry);
        form.append(&error);
        form.append(&buttons);
        Self { ssid: ssid.to_owned(), form, note, entry, spinner, connect, cancel, error }
    }

    fn set_note(&self, text: Option<&str>) {
        self.note.set_text(text.unwrap_or_default());
        self.note.set_visible(text.is_some());
    }

    fn set_busy(&self, busy: bool) {
        for w in [self.entry.upcast_ref::<gtk::Widget>(), self.connect.upcast_ref(), self.cancel.upcast_ref()] {
            w.set_sensitive(!busy);
        }
        self.spinner.set_spinning(busy);
        self.spinner.set_visible(busy);
        if busy {
            self.error.set_visible(false);
        }
    }

    fn detach(&self) {
        if let Some(parent) = self.form.parent().and_downcast::<gtk::Box>() {
            parent.remove(&self.form);
        }
    }
}

struct TimeLapse {
    widget: gtk::Box,
    ctx: Ctx,
    speed: Segmented,
    readout: gtk::Label,
}

impl TimeLapse {
    fn new(ctx: &Ctx) -> Rc<Self> {
        let widget = vbox(4);
        widget.append(&section("Time-lapse"));
        let row = hbox(8);
        let speed = Segmented::new(&[(None, "1×"), (None, "60×"), (None, "600×")]);
        speed.set_tooltips(&["Real time", "One hour per minute", "Ten hours per minute"]);
        speed.widget.set_hexpand(true);
        row.append(&speed.widget);
        row.append(&IconView::new(Icon::Clock, 14).widget);
        let readout = label("", &["mj-num"]);
        readout.set_width_chars(5);
        row.append(&readout);
        widget.append(&row);
        let this = Rc::new(Self { widget, ctx: ctx.clone(), speed, readout });
        let c = ctx.clone();
        this.speed.connect_selected(move |i| match i {
            0 => c.clock.reset(),
            _ => c.clock.set_scale(TIME_SCALES[i]),
        });
        this.tick();
        this
    }

    fn tick(&self) {
        let clock = &self.ctx.clock;
        self.readout.set_text(&format::hhmm(clock.minute()));
        let i = if clock.is_real() {
            0
        } else {
            TIME_SCALES.iter().position(|s| (s - clock.scale()).abs() < 0.5).unwrap_or(0)
        };
        if self.speed.selected() != Some(i) {
            self.speed.set_selected(i);
        }
    }

    fn bind(self: Rc<Self>, root: &gtk::Box) {
        let source: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let (this, src) = (self.clone(), source.clone());
        root.connect_map(move |_| {
            this.tick();
            let t = this.clone();
            let id = glib::timeout_add_local(Duration::from_millis(250), move || {
                t.tick();
                glib::ControlFlow::Continue
            });
            if let Some(old) = src.replace(Some(id)) {
                old.remove();
            }
        });
        root.connect_unmap(move |_| {
            if let Some(id) = source.take() {
                id.remove();
            }
        });
    }
}

fn session_bar(ctx: &Ctx, err: &ErrorLine, root: &gtk::Box) -> gtk::Stack {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .css_classes(["mj-control-footer"])
        .build();
    follow_style(&stack, |st, s| st.set_transition_duration(transition_ms(s)));

    let actions = hbox(2);
    actions.append(&label("Session", &["mj-dim"]));
    actions.append(&spacer());
    let confirm = hbox(6);
    let question = label("", &[]);
    question.set_hexpand(true);
    let cancel = gtk::Button::builder().label("Cancel").css_classes(["flat"]).valign(gtk::Align::Center).build();
    let go = gtk::Button::builder().css_classes(["mj-primary"]).valign(gtk::Align::Center).build();
    confirm.append(&question);
    confirm.append(&cancel);
    confirm.append(&go);
    stack.add_named(&actions, Some("actions"));
    stack.add_named(&confirm, Some("confirm"));

    let chosen: Rc<Cell<Option<SessionAction>>> = Rc::default();
    for (action, icon, text) in SESSION {
        let b = icon_button_text(icon, action.label(), text);
        let (ctx, err, stack, chosen, question, go) =
            (ctx.clone(), err.clone(), stack.clone(), chosen.clone(), question.clone(), go.clone());
        b.connect_clicked(move |_| match action {
            SessionAction::Lock | SessionAction::Suspend => run_session(&ctx, &err, action),
            _ => {
                chosen.set(Some(action));
                question.set_text(&format!("{} now?", action.label()));
                go.set_label(action.label());
                stack.set_visible_child_name("confirm");
                go.grab_focus();
            }
        });
        actions.append(&b);
    }
    {
        let (stack, chosen) = (stack.clone(), chosen.clone());
        cancel.connect_clicked(move |_| {
            chosen.set(None);
            stack.set_visible_child_name("actions");
        });
    }
    {
        let (ctx, err, stack, chosen) = (ctx.clone(), err.clone(), stack.clone(), chosen.clone());
        go.connect_clicked(move |_| {
            stack.set_visible_child_name("actions");
            if let Some(a) = chosen.take() {
                run_session(&ctx, &err, a);
            }
        });
    }
    {
        let stack = stack.clone();
        root.connect_unmap(move |_| {
            chosen.set(None);
            stack.set_visible_child_name("actions");
        });
    }
    stack
}

fn run_session(ctx: &Ctx, err: &ErrorLine, action: SessionAction) {
    let routed = match action {
        SessionAction::Logout => Some(Action::Logout),
        SessionAction::Lock => Some(Action::Lock),
        _ => None,
    };
    if let Some(a) = routed {
        ctx.dismiss_overlays();
        ctx.perform(a);
        return;
    }
    let power = ctx.platform.power.clone();
    let (ctx, err) = (ctx.clone(), err.clone());
    ctx.dismiss_overlays();
    spawn(
        move || power.session(action),
        move |res| match res {
            Ok(()) if ctx.preview => {
                ctx.notify(
                    NOTIFY_APP,
                    action.label(),
                    "Ran in the simulated session. The host machine was not touched.",
                    Some(session_icon(action)),
                );
            }
            Ok(()) => err.clear("Session"),
            Err(e) => {
                ctx.notify(NOTIFY_APP, &format!("{} failed", action.label()), &e.to_string(), Some("warning"));
                err.show("Session", &e);
            }
        },
    );
}

fn session_icon(action: SessionAction) -> &'static str {
    match action {
        SessionAction::Lock => "lock",
        SessionAction::Suspend => "sleep",
        _ => "power",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batt(percent: f32, state: BatteryState, minutes: Option<u32>, ac: bool) -> BatteryInfo {
        BatteryInfo { percent, state, minutes_remaining: minutes, ac_online: ac }
    }

    #[test]
    fn battery_line() {
        assert_eq!(battery_text(&batt(82.4, BatteryState::Discharging, Some(185), false)), "82% · 3h 05m left");
        assert_eq!(battery_text(&batt(64.0, BatteryState::Charging, Some(40), true)), "64% · 40m to full");
        assert_eq!(battery_text(&batt(100.0, BatteryState::Full, None, true)), "100% · Full");
        assert_eq!(battery_text(&batt(50.0, BatteryState::Unknown, None, false)), "50%");
    }

    #[test]
    fn wifi_line() {
        let off = NetworkState { wifi_enabled: false, link: None };
        assert_eq!(wifi_status(&off), "Off");
        assert_eq!(wifi_icon(&off), Icon::WifiOff);
        let idle = NetworkState { wifi_enabled: true, link: None };
        assert_eq!(wifi_status(&idle), "Not connected");
        let on = NetworkState {
            wifi_enabled: true,
            link: Some(mojave_core::system::Link {
                kind: LinkKind::Wifi,
                interface: "wlan0".into(),
                name: "Basecamp".into(),
                signal: Some(45),
                address: None,
            }),
        };
        assert_eq!(wifi_status(&on), "Basecamp");
        assert_eq!(wifi_icon(&on), Icon::Wifi(2));
    }

    #[test]
    fn password_prompt_only_for_unknown_secured() {
        let net = |security, connected, saved| WifiNetwork {
            ssid: "Basecamp".into(),
            signal: 60,
            security,
            connected,
            saved,
        };
        assert!(needs_password(&net(WifiSecurity::Psk, false, false)));
        assert!(needs_password(&net(WifiSecurity::Sae, false, false)));
        assert!(needs_password(&net(WifiSecurity::PskSae, false, false)));
        assert!(!needs_password(&net(WifiSecurity::Psk, false, true)));
        assert!(!needs_password(&net(WifiSecurity::Open, false, false)));
        assert!(!needs_password(&net(WifiSecurity::Owe, false, false)));
        assert!(!needs_password(&net(WifiSecurity::Wep, false, false)));
        assert!(!needs_password(&net(WifiSecurity::Enterprise, false, false)));
        assert!(!needs_password(&net(WifiSecurity::Psk, true, false)));
    }
}
