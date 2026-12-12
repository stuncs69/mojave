use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::PowerProfile;
use mojave_core::ipc::Event;
use mojave_ui::Ctx;
use mojave_ui::widgets::{self, Segmented};

use crate::form::{self, group, row};

fn u(v: u32) -> f64 {
    f64::from(v)
}

fn to_u32(v: f64) -> u32 {
    v.round().max(0.0) as u32
}

pub fn tiling(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    let t = |f: fn(&mojave_core::config::Tiling) -> u32| move |c: &mojave_core::config::Config| u(f(&c.tiling));
    group(
        &col,
        "Layout",
        &[
            row(
                "Workspaces",
                &form::spin(ctx, (1.0, 10.0, 1.0), 0, t(|t| t.workspaces), |c, v| c.tiling.workspaces = to_u32(v)),
                "",
            ),
            row(
                "Split ratio",
                &form::scale(
                    ctx,
                    (0.3, 0.7, 0.01),
                    |v| format!("{v:.2}"),
                    |c| f64::from(c.tiling.split_ratio),
                    |c, v| c.tiling.split_ratio = ((v * 100.0).round() / 100.0) as f32,
                ),
                "Share of the area given to the first window of a new split.",
            ),
            row(
                "Gapless monocle",
                &form::switch(ctx, |c| c.tiling.gapless_monocle, |c, v| c.tiling.gapless_monocle = v).widget,
                "Hide gaps and borders when a workspace holds a single window.",
            ),
            row(
                "Focus follows pointer",
                &form::switch(ctx, |c| c.tiling.focus_follows_pointer, |c, v| c.tiling.focus_follows_pointer = v)
                    .widget,
                "",
            ),
        ],
    );
    group(
        &col,
        "Windows",
        &[
            row(
                "Window gap",
                &form::spin(ctx, (0.0, 48.0, 1.0), 0, t(|t| t.window_gap), |c, v| c.tiling.window_gap = to_u32(v)),
                "Pixels between tiled windows and around the screen edge.",
            ),
            row(
                "Border width",
                &form::spin(ctx, (0.0, 8.0, 1.0), 0, t(|t| t.border_width), |c, v| c.tiling.border_width = to_u32(v)),
                "",
            ),
            row(
                "Corner radius",
                &form::spin(ctx, (0.0, 16.0, 1.0), 0, t(|t| t.corner_radius), |c, v| {
                    c.tiling.corner_radius = to_u32(v)
                }),
                "Applied by the compositor.",
            ),
        ],
    );
    let note = widgets::caption(
        "On FreeBSD these settings feed bspwmrc and picom.conf through `mojavectl generate`; System › Export writes them now.",
    );
    note.set_margin_top(8);
    col.append(&note);
    sw.upcast()
}

pub fn statusbar(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    group(
        &col,
        "Statusbar",
        &[
            row(
                "Height",
                &form::spin(ctx, (18.0, 40.0, 1.0), 0, |c| u(c.bar.height), |c, v| c.bar.height = to_u32(v)),
                "Pixels; bspwm reserves this much at the top of the screen.",
            ),
            row("Show seconds", &form::switch(ctx, |c| c.bar.show_seconds, |c, v| c.bar.show_seconds = v).widget, ""),
            row("Show date", &form::switch(ctx, |c| c.bar.show_date, |c, v| c.bar.show_date = v).widget, ""),
        ],
    );
    sw.upcast()
}

pub fn notifications(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    let dnd = form::switch(ctx, |c| c.notifications.do_not_disturb, |c, v| c.notifications.do_not_disturb = v);

    let c = ctx.clone();
    dnd.switch.connect_active_notify(move |s| c.notifier.set_dnd(s.is_active()));
    let (config, weak) = (ctx.config.clone(), dnd.switch.downgrade());
    ctx.notifier.connect(move |e| {
        if let (Event::DoNotDisturb { enabled }, Some(_)) = (e, weak.upgrade()) {
            let enabled = *enabled;
            config.update(|cfg| cfg.notifications.do_not_disturb = enabled);
        }
    });
    group(
        &col,
        "Popups",
        &[
            row("Do not disturb", &dnd.widget, "Popups are held back; notifications still collect in the history."),
            row(
                "Timeout",
                &form::spin(
                    ctx,
                    (1.0, 60.0, 1.0),
                    0,
                    |c| u(c.notifications.timeout_secs),
                    |c, v| c.notifications.timeout_secs = to_u32(v),
                ),
                "Seconds a popup stays on screen.",
            ),
            row(
                "Max visible",
                &form::spin(
                    ctx,
                    (1.0, 10.0, 1.0),
                    0,
                    |c| u(c.notifications.max_visible),
                    |c, v| c.notifications.max_visible = to_u32(v),
                ),
                "",
            ),
        ],
    );
    group(
        &col,
        "History",
        &[row(
            "History limit",
            &form::spin(
                ctx,
                (10.0, 1000.0, 10.0),
                0,
                |c| u(c.notifications.history_limit),
                |c, v| c.notifications.history_limit = to_u32(v),
            ),
            "Oldest entries are dropped beyond this count.",
        )],
    );
    sw.upcast()
}

pub fn power(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    let seg = Segmented::new(&PowerProfile::ALL.map(|p| (None, p.label())));
    let index = |p: PowerProfile| PowerProfile::ALL.iter().position(|x| *x == p).unwrap_or(1);
    seg.set_selected(index(ctx.config.get().power.profile));
    let status = widgets::caption("");
    status.add_css_class("mj-error");
    status.set_visible(false);
    let (c, st) = (ctx.clone(), status.clone());
    seg.connect_selected(move |i| {
        let p = PowerProfile::ALL[i];
        c.config.update(|cfg| cfg.power.profile = p);
        let (power, st) = (c.platform.power.clone(), st.clone());
        glib::spawn_future_local(async move {
            let r = gtk::gio::spawn_blocking(move || power.set_profile(p).map_err(|e| e.to_string()))
                .await
                .unwrap_or_else(|_| Err("power backend panicked".into()));
            match r {
                Ok(()) => st.set_visible(false),
                Err(e) => {
                    st.set_text(&format!("Saved, but not applied: {e}."));
                    st.set_visible(true);
                }
            }
        });
    });
    let s = seg.clone();
    form::on_config(ctx, &seg.widget, move |_, cfg| s.set_selected(index(cfg.power.profile)));
    seg.widget.set_width_request(240);
    seg.widget.set_hexpand(false);
    let profile = row("Profile", &seg.widget, "");
    profile.append(&status);
    group(
        &col,
        "Power",
        &[
            profile,
            row(
                "Lock after idle",
                &form::spin(
                    ctx,
                    (0.0, 240.0, 5.0),
                    0,
                    |c| u(c.power.idle_lock_minutes),
                    |c, v| c.power.idle_lock_minutes = to_u32(v),
                ),
                "Minutes without input before the screen locks; 0 turns it off, but idle suspend still locks first.",
            ),
            row(
                "Idle suspend",
                &form::spin(
                    ctx,
                    (0.0, 240.0, 5.0),
                    0,
                    |c| u(c.power.idle_suspend_minutes),
                    |c, v| c.power.idle_suspend_minutes = to_u32(v),
                ),
                "Minutes without input before the screen locks and the computer suspends; 0 never suspends.",
            ),
            row(
                "Low battery warning",
                &form::spin(
                    ctx,
                    (5.0, 50.0, 1.0),
                    0,
                    |c| u(c.power.low_battery_percent),
                    |c, v| c.power.low_battery_percent = to_u32(v),
                ),
                "Warn when the battery drops below this percentage.",
            ),
        ],
    );
    sw.upcast()
}

pub fn launcher(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    group(
        &col,
        "Launcher",
        &[
            row(
                "Terminal",
                &form::text(ctx, 18, |c| c.launcher.terminal.clone(), |c, v| c.launcher.terminal = v),
                "Command run for the terminal action and for terminal applications.",
            ),
            row(
                "Max results",
                &form::spin(
                    ctx,
                    (3.0, 30.0, 1.0),
                    0,
                    |c| u(c.launcher.max_results),
                    |c, v| c.launcher.max_results = to_u32(v),
                ),
                "",
            ),
        ],
    );
    sw.upcast()
}
