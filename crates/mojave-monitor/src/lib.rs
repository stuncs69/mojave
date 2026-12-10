mod layout;
mod procs;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};
use mojave_core::UiStyle;
use mojave_core::system::{HostInfo, SystemSample};
use mojave_ui::feed::HISTORY;
use mojave_ui::standalone::AppSpec;
use mojave_ui::theme::StyleLayers;
use mojave_ui::widgets::{MeterRow, Sparkline, hbox, label, spacer, vbox};
use mojave_ui::{Ctx, Icon, IconView, ThemeController, format};

pub const APP: AppSpec =
    AppSpec { name: "mojave-monitor", id: "org.mojave.Monitor", title: "Monitor", width: 900, height: 620 };

const HOT: f32 = 85.0;
const LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];
const CARD_MIN_WIDTH: i32 = 300;
const BLOCK: f64 = 4.0;

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css(ctx);
    let root = vbox(0);
    root.add_css_class("mj-monitor");
    let view = Rc::new(View::new(ctx));
    let procs = procs::Processes::new(ctx);

    let body = vbox(0);
    body.set_layout_manager(Some(layout::Split::new()));
    body.set_vexpand(true);
    body.append(&view.scroller);
    body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    body.append(&procs.widget);
    root.append(&view.header);
    root.append(&body);

    {
        let history = ctx.feed.history();
        let last = history.len().saturating_sub(1);
        for (i, s) in history.iter().enumerate() {
            view.push(s);
            if i == last {
                view.show(s);
            }
        }
    }
    let weak = Rc::downgrade(&view);
    ctx.feed.connect_sample(move |s| {
        if let Some(v) = weak.upgrade() {
            v.push(s);
            v.show(s);
        }
    });

    let system = ctx.platform.system.clone();
    let weak = Rc::downgrade(&view);
    glib::spawn_future_local(async move {
        let Ok(host) = gio::spawn_blocking(move || system.host()).await else { return };
        if let Some(v) = weak.upgrade() {
            v.set_host(&host);
        }
    });

    let weak = Rc::downgrade(&procs);
    root.connect_unmap(move |_| {
        if let Some(p) = weak.upgrade() {
            p.stop();
        }
    });

    root.connect_map(move |_| {
        let _ = &view;
        procs.start();
    });
    root.upcast()
}

fn install_css(ctx: &Ctx) {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    ctx.theme.add_style_layers(LAYERS);
}

fn freq_text(mhz: Option<u32>) -> String {
    match mhz {
        Some(m) if m >= 1000 => format!("{:.2} GHz", m as f32 / 1000.0),
        Some(m) => format!("{m} MHz"),
        None => "—".into(),
    }
}

fn temp_text(c: Option<f32>) -> String {
    c.map_or_else(|| "—".into(), |c| format!("{c:.0} °C"))
}

fn swap_text(used: u64, total: u64) -> String {
    if total == 0 { "none".into() } else { format!("{} / {}", format::bytes(used), format::bytes(total)) }
}

fn fraction(used: u64, total: u64) -> f64 {
    if total == 0 { 0.0 } else { used as f64 / total as f64 }
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

fn card(icon: Icon, title: &str) -> (gtk::Box, gtk::Box) {
    let card = vbox(6);
    card.add_css_class("mj-card");
    card.set_size_request(CARD_MIN_WIDTH, -1);
    let head = hbox(8);
    let i = IconView::decorative(icon, 14).widget;
    i.add_css_class("mj-dim");
    i.set_valign(gtk::Align::Center);
    head.append(&i);
    let t = label(title, &["mj-heading"]);
    t.set_valign(gtk::Align::BaselineCenter);
    head.append(&t);
    card.append(&head);
    (card, head)
}

fn pair(head: &gtk::Box, key: &str) -> gtk::Label {
    let k = label(key, &["mj-dim", "mj-caption"]);
    k.set_valign(gtk::Align::BaselineCenter);
    let v = label("—", &["mj-num"]);
    v.set_valign(gtk::Align::BaselineCenter);
    head.append(&k);
    head.append(&v);
    v
}

fn big(head: &gtk::Box) -> gtk::Label {
    let l = label("—", &["mj-big", "mj-num"]);
    l.set_valign(gtk::Align::BaselineCenter);
    head.append(&l);
    l
}

struct ThreadBars {
    area: gtk::DrawingArea,
    values: Rc<RefCell<Vec<f32>>>,
}

impl ThreadBars {
    fn new(theme: ThemeController) -> Self {
        let values: Rc<RefCell<Vec<f32>>> = Rc::default();
        let area = gtk::DrawingArea::builder().content_height(26).has_tooltip(true).build();
        let v = values.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let v = v.borrow();
            if v.is_empty() {
                return;
            }
            let t = theme.tokens();
            let style = mojave_ui::widgets::current_style();
            let (w, h) = (f64::from(w), f64::from(h));
            let slot = w / v.len() as f64;
            let gap = if slot >= 6.0 { 2.0 } else { 1.0 };
            let bw = (slot - gap).max(1.0);
            for (i, pct) in v.iter().enumerate() {
                let x = (i as f64 * slot).round();
                let c = if *pct > HOT { t.accent } else { t.accent2 };
                let frac = (f64::from(*pct) / 100.0).clamp(0.0, 1.0);
                match style {
                    UiStyle::Console => {
                        let blocks = (h / BLOCK).floor().max(1.0) as usize;
                        let lit = (frac * blocks as f64).round() as usize;
                        for b in 0..blocks {
                            let col = if b < lit { c } else { t.border };
                            cr.set_source_rgb(f64::from(col.r), f64::from(col.g), f64::from(col.b));
                            cr.rectangle(x, h - (b + 1) as f64 * BLOCK, bw, BLOCK - 1.0);
                            let _ = cr.fill();
                        }
                    }
                    _ => {
                        let _ = cr.save();
                        if style == UiStyle::Soft {
                            rounded(cr, x, 0.0, bw, h, (bw / 2.0).min(4.0));
                            cr.clip();
                        }
                        cr.set_source_rgb(f64::from(t.border.r), f64::from(t.border.g), f64::from(t.border.b));
                        cr.rectangle(x, 0.0, bw, h);
                        let _ = cr.fill();
                        let fh = frac * h;
                        cr.set_source_rgb(f64::from(c.r), f64::from(c.g), f64::from(c.b));
                        cr.rectangle(x, h - fh, bw, fh);
                        let _ = cr.fill();
                        let _ = cr.restore();
                    }
                }
            }
        });
        mojave_ui::widgets::follow_style(&area, |a, _| a.queue_draw());
        let v = values.clone();
        area.connect_query_tooltip(move |a, x, _, _, tip| {
            let v = v.borrow();
            let i = (x.max(0) as usize * v.len()) / a.width().max(1) as usize;
            let Some(pct) = v.get(i) else { return false };
            tip.set_text(Some(&format!("Thread {} · {pct:.0}%", i + 1)));
            true
        });
        Self { area, values }
    }

    fn set(&self, cores: &[f32]) {
        let mut v = self.values.borrow_mut();
        v.clear();
        v.extend_from_slice(cores);
        self.area.queue_draw();
    }
}

struct View {
    header: gtk::Box,
    scroller: gtk::ScrolledWindow,
    hostname: gtk::Label,
    os: gtk::Label,
    machine: gtk::Label,
    simulated: gtk::Label,
    uptime: gtk::Label,
    load: gtk::Label,
    cpu: gtk::Label,
    cpu_spark: Sparkline,
    freq: gtk::Label,
    temp: gtk::Label,
    threads: ThreadBars,
    cpu_model: gtk::Label,
    mem: gtk::Label,
    mem_row: MeterRow,
    swap_row: MeterRow,
    mem_spark: Sparkline,
    rx: gtk::Label,
    tx: gtk::Label,
    rx_spark: Sparkline,
    tx_spark: Sparkline,
    disks_box: gtk::Box,
    disk_count: gtk::Label,
    disks: RefCell<Vec<(String, MeterRow)>>,
}

impl View {
    fn new(ctx: &Ctx) -> Self {
        let header = mojave_ui::widgets::toolbar();
        let hostname = label("", &["mj-heading"]);
        let os = label("", &["mj-dim"]);
        let machine = label("", &["mj-faint"]);
        for l in [&hostname, &os, &machine] {
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        let simulated = label("Simulated hardware", &["mj-caption"]);
        simulated.set_visible(false);
        let uptime = label("", &["mj-num", "mj-dim"]);
        let load = label("", &["mj-num"]);
        load.set_tooltip_text(Some("Load average over 1, 5 and 15 minutes"));
        header.append(&hostname);
        header.append(&os);
        header.append(&machine);
        header.append(&simulated);
        header.append(&spacer());
        header.append(&uptime);
        header.append(&load);
        header.set_spacing(10);

        let (cpu_card, head) = card(Icon::Cpu, "CPU");
        let cpu = big(&head);
        head.append(&spacer());
        let freq = pair(&head, "Clock");
        let temp = pair(&head, "Temp");
        let cpu_spark = Sparkline::new(HISTORY, Some(100.0), 44);
        cpu_spark.widget.set_tooltip_text(Some("Total CPU, last 2 minutes"));
        let threads = ThreadBars::new(ctx.theme.clone());
        let cpu_model = label("", &["mj-caption"]);
        cpu_model.set_ellipsize(gtk::pango::EllipsizeMode::End);
        cpu_card.append(&cpu_spark.widget);
        cpu_card.append(&threads.area);
        cpu_card.append(&cpu_model);

        let (mem_card, head) = card(Icon::Memory, "Memory");
        let mem = big(&head);
        let mem_row = MeterRow::new(None, "Used");
        let swap_row = MeterRow::new(None, "Swap");
        let mem_spark = Sparkline::new(HISTORY, Some(100.0), 28);
        mem_spark.widget.set_tooltip_text(Some("Memory in use, last 2 minutes"));
        mem_card.append(&mem_row.widget);
        mem_card.append(&swap_row.widget);
        mem_card.append(&mem_spark.widget);

        let (net_card, _) = card(Icon::Network, "Network");
        let net_row = |name: &str, tip: &str, muted: bool| {
            let row = hbox(10);
            let text = vbox(0);
            text.set_valign(gtk::Align::Center);
            text.append(&label(name, &["mj-caption"]));
            let value = label("—", &["mj-num", "mj-heading"]);
            value.set_width_chars(10);
            text.append(&value);
            let spark = Sparkline::new(HISTORY, None, 30);
            spark.widget.set_hexpand(true);
            if muted {
                spark.widget.add_css_class("mj-muted");
            }
            row.set_tooltip_text(Some(tip));
            row.append(&text);
            row.append(&spark.widget);
            net_card.append(&row);
            (value, spark)
        };
        let (rx, rx_spark) = net_row("Receive", "Received, all physical interfaces; graph scales to its peak", false);
        let (tx, tx_spark) = net_row("Send", "Sent, all physical interfaces; graph scales to its peak", true);

        let (disk_card, head) = card(Icon::Disk, "Disks");
        head.append(&spacer());
        let disk_count = label("", &["mj-caption"]);
        head.append(&disk_count);
        let disks_box = vbox(2);
        disk_card.append(&disks_box);

        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .min_children_per_line(1)
            .max_children_per_line(2)
            .row_spacing(6)
            .column_spacing(6)
            .valign(gtk::Align::Start)
            .build();
        for c in [&cpu_card, &mem_card, &net_card, &disk_card] {
            flow.append(c);
            if let Some(child) = c.parent() {
                child.set_focusable(false);
            }
        }
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&flow)
            .build();

        Self {
            header,
            scroller,
            hostname,
            os,
            machine,
            simulated,
            uptime,
            load,
            cpu,
            cpu_spark,
            freq,
            temp,
            threads,
            cpu_model,
            mem,
            mem_row,
            swap_row,
            mem_spark,
            rx,
            tx,
            rx_spark,
            tx_spark,
            disks_box,
            disk_count,
            disks: RefCell::default(),
        }
    }

    fn set_host(&self, h: &HostInfo) {
        self.hostname.set_text(&h.hostname);
        self.os.set_text(&h.os);
        self.os.set_tooltip_text(Some(&h.kernel));
        self.machine.set_text(&h.machine);
        self.machine.set_visible(!h.machine.is_empty());
        self.simulated.set_visible(h.simulated);
        let model = if h.cpu_model.is_empty() { "Unknown CPU" } else { &h.cpu_model };
        self.cpu_model.set_text(&format!("{model} · {} threads", h.cpu_threads));
    }

    fn push(&self, s: &SystemSample) {
        self.cpu_spark.push(s.cpu_total);
        self.mem_spark.push(s.memory_fraction() * 100.0);
        self.rx_spark.push(s.net_rx_bps as f32);
        self.tx_spark.push(s.net_tx_bps as f32);
    }

    fn show(&self, s: &SystemSample) {
        self.uptime.set_text(&format!("up {}", format::uptime(s.uptime_secs)));
        self.load.set_text(&format!("load {:.2} {:.2} {:.2}", s.load[0], s.load[1], s.load[2]));

        let hot = s.cpu_total > HOT;
        self.cpu.set_text(&format!("{:.0}%", s.cpu_total));
        set_class(&self.cpu, "mj-accent-text", hot);
        set_class(&self.cpu_spark.widget, "mj-hot", hot);
        self.freq.set_text(&freq_text(s.cpu_freq_mhz));
        self.temp.set_text(&temp_text(s.temperature_c));
        self.threads.set(&s.cpu_cores);

        let mf = fraction(s.memory_used, s.memory_total);
        self.mem.set_text(&format!("{:.0}%", mf * 100.0));
        self.mem_row.set(mf, &format!("{} / {}", format::bytes(s.memory_used), format::bytes(s.memory_total)), 0.9);
        self.swap_row.set(fraction(s.swap_used, s.swap_total), &swap_text(s.swap_used, s.swap_total), 0.9);

        self.rx.set_text(&format::rate(s.net_rx_bps));
        self.tx.set_text(&format::rate(s.net_tx_bps));

        let mut disks = self.disks.borrow_mut();
        if !disks.iter().map(|(m, _)| m).eq(s.disks.iter().map(|d| &d.mount)) {
            while let Some(c) = self.disks_box.first_child() {
                self.disks_box.remove(&c);
            }
            disks.clear();
            for d in &s.disks {
                let row = MeterRow::new(None, &d.mount);
                if let Some(name) = row.widget.first_child().and_downcast::<gtk::Label>() {
                    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                    name.set_max_width_chars(14);
                    name.set_tooltip_text(Some(&format!("{} · {}", d.mount, d.filesystem)));
                }
                self.disks_box.append(&row.widget);
                disks.push((d.mount.clone(), row));
            }
            self.disk_count.set_text(&match disks.len() {
                0 => "none mounted".into(),
                1 => "1 volume".into(),
                n => format!("{n} volumes"),
            });
        }
        for ((_, row), d) in disks.iter().zip(&s.disks) {
            row.set(fraction(d.used, d.total), &format!("{} / {}", format::bytes(d.used), format::bytes(d.total)), 0.9);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_values_show_a_dash() {
        assert_eq!(freq_text(None), "—");
        assert_eq!(temp_text(None), "—");
        assert_eq!(freq_text(Some(3228)), "3.23 GHz");
        assert_eq!(freq_text(Some(800)), "800 MHz");
        assert_eq!(temp_text(Some(54.4)), "54 °C");
        assert_eq!(swap_text(0, 0), "none");
    }
}
