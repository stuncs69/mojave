use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::cairo::ImageSurface;
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::config::{Config, MIN_BACKGROUND_OPACITY};
use mojave_core::phase::{AppearanceMode, DaySchedule, Phase, solar_times};
use mojave_core::time::LocalTime;
use mojave_theme::color::Rgb;
use mojave_theme::{Appearance, Tokens, wallpaper};
use mojave_ui::appearance::schedule;
use mojave_ui::format::hhmm;
use mojave_ui::widgets::{self, Segmented};
use mojave_ui::{Ctx, Icon, IconView};

use crate::form::{self, group, row};

const THUMB_W: i32 = 120;
const THUMB_H: i32 = 75;
const SWATCH_H: i32 = 6;

pub fn select_style(cfg: &mut Config, style: UiStyle) {
    cfg.apply_style(style);
}

pub(crate) fn heading(col: &gtk::Box, text: &str) {
    let l = widgets::label(text, &["mj-title"]);
    l.set_margin_top(if col.first_child().is_none() { 2 } else { 20 });
    l.set_margin_bottom(2);
    col.append(&l);
}

fn mode_at(i: usize) -> AppearanceMode {
    match i {
        0 => AppearanceMode::Adaptive,
        n => AppearanceMode::Fixed(Phase::ALL[n - 1]),
    }
}

fn mode_index(m: AppearanceMode) -> usize {
    match m {
        AppearanceMode::Adaptive => 0,
        AppearanceMode::Fixed(p) => p.index() + 1,
    }
}

fn phase_look(s: &DaySchedule, p: Phase) -> Appearance {
    Appearance::fixed(p, s.sun_at(s.representative_minute(p)))
}

fn adaptive_look(s: &DaySchedule, now: &LocalTime) -> Appearance {
    let m = now.minute_of_day();
    Appearance::resolve(s.state_at(m), s.sun_at(m))
}

fn visibly_different(a: &Appearance, b: &Appearance) -> bool {
    a.palette != b.palette || (a.sun.elevation - b.sun.elevation).abs() > 0.01
}

pub fn parse_coord(text: &str, name: &str, limit: f64) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    match t.parse::<f64>() {
        Ok(v) if v.is_finite() && v.abs() <= limit => Ok(Some(v)),
        Ok(_) => Err(format!("{name} must be between −{limit} and {limit}.")),
        Err(_) => Err(format!("{name} must be a decimal number, e.g. 35.68.")),
    }
}

fn coord_text(v: Option<f64>) -> String {
    v.map(|v| format!("{v}")).unwrap_or_default()
}

#[derive(Clone)]
struct Thumb {
    area: gtk::DrawingArea,
    state: Rc<RefCell<ThumbState>>,
}

struct ThumbState {
    look: Appearance,
    surface: Option<(i32, ImageSurface)>,
}

impl Thumb {
    fn new(look: Appearance) -> Self {
        let area = gtk::DrawingArea::builder()
            .content_width(THUMB_W)
            .content_height(THUMB_H + 4 + SWATCH_H)
            .halign(gtk::Align::Center)
            .build();
        let state = Rc::new(RefCell::new(ThumbState { look, surface: None }));
        let st = state.clone();
        area.set_draw_func(move |area, cr, _, _| {
            let mut s = st.borrow_mut();
            let scale = area.scale_factor().max(1);
            if s.surface.as_ref().is_none_or(|(sc, _)| *sc != scale) {
                s.surface = render(&s.look, scale).map(|x| (scale, x));
            }
            let (w, h) = (f64::from(THUMB_W), f64::from(THUMB_H));
            rounded(cr, 0.0, 0.0, w, h, 3.0);
            if let Some((_, surface)) = &s.surface {
                let _ = cr.set_source_surface(surface, 0.0, 0.0);
                let _ = cr.fill();
            }
            let t = Tokens::derive(&s.look.palette);
            let colors: [Rgb; 5] = [t.bg, t.surface, t.fg, t.accent, t.accent2];
            let seg = (w - 4.0) / 5.0;
            let edge = t.border_strong;
            cr.set_line_width(1.0);
            for (i, c) in colors.iter().enumerate() {
                rounded(cr, i as f64 * (seg + 1.0) + 0.5, h + 4.5, seg - 1.0, f64::from(SWATCH_H) - 1.0, 1.5);
                cr.set_source_rgb(f64::from(c.r), f64::from(c.g), f64::from(c.b));
                let _ = cr.fill_preserve();
                cr.set_source_rgb(f64::from(edge.r), f64::from(edge.g), f64::from(edge.b));
                let _ = cr.stroke();
            }
        });
        Self { area, state }
    }

    fn set(&self, look: Appearance) {
        let mut s = self.state.borrow_mut();
        if visibly_different(&s.look, &look) {
            s.look = look;
            s.surface = None;
            self.area.queue_draw();
        }
    }
}

pub(crate) fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, 2.0 * FRAC_PI_2);
    cr.arc(x + r, y + r, r, 2.0 * FRAC_PI_2, 3.0 * FRAC_PI_2);
    cr.close_path();
}

fn render(look: &Appearance, scale: i32) -> Option<ImageSurface> {
    let (w, h) = (THUMB_W * scale, THUMB_H * scale);
    let mut rgba = Vec::new();
    let env = wallpaper::Environment::new(look.state, look.sun);
    wallpaper::render(wallpaper::SceneId::FujiDawnLake, &env, 0.0, w as u32, h as u32, &mut rgba);
    let surface = crate::wallpaper::surface(&rgba, w, h)?;
    surface.set_device_scale(f64::from(scale), f64::from(scale));
    Some(surface)
}

struct Card {
    thumb: Thumb,
    sub: gtk::Label,
}

fn card(icon: Icon, title: &str, look: Appearance) -> (gtk::FlowBoxChild, Card) {
    let b = widgets::vbox(5);
    b.add_css_class("mj-mode-card");
    let thumb = Thumb::new(look);
    b.append(&thumb.area);
    let line = widgets::hbox(5);
    line.append(&IconView::new(icon, 13).widget);
    line.append(&widgets::label(title, &["mj-heading"]));
    b.append(&line);
    let sub = widgets::label("", &["mj-caption", "mj-num"]);
    b.append(&sub);
    let child = gtk::FlowBoxChild::new();
    child.set_child(Some(&b));
    child.update_property(&[gtk::accessible::Property::Label(title)]);
    (child, Card { thumb, sub })
}

fn style_picker(ctx: &Ctx, col: &gtk::Box) {
    col.append(&widgets::section("Style"));
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .activate_on_single_click(true)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(4)
        .column_spacing(8)
        .row_spacing(8)
        .css_classes(["mj-mode-grid", "mj-style-grid"])
        .build();
    grid.update_property(&[gtk::accessible::Property::Label("Interface style")]);
    for style in UiStyle::ALL {
        let b = widgets::vbox(3);
        b.add_css_class("mj-mode-card");
        b.add_css_class("mj-style-card");
        b.append(&widgets::label(style.label(), &["mj-heading"]));
        let d = widgets::caption(style.description());
        d.set_width_chars(12);
        d.set_max_width_chars(16);
        d.set_valign(gtk::Align::Start);
        d.set_vexpand(true);
        b.append(&d);
        let child = gtk::FlowBoxChild::new();
        child.set_child(Some(&b));
        child.update_property(&[
            gtk::accessible::Property::Label(&format!("Mojave {}", style.label())),
            gtk::accessible::Property::Description(style.description()),
        ]);
        grid.append(&child);
    }
    let index = |s: UiStyle| UiStyle::ALL.iter().position(|x| *x == s).unwrap_or(0) as i32;
    let guard = Rc::new(Cell::new(false));
    let select = {
        let guard = guard.clone();
        move |grid: &gtk::FlowBox, s: UiStyle| {
            let Some(child) = grid.child_at_index(index(s)) else { return };
            if !child.is_selected() {
                guard.set(true);
                grid.select_child(&child);
                guard.set(false);
            }
        }
    };
    select(&grid, ctx.config.get().appearance.style);
    let c = ctx.clone();
    grid.connect_selected_children_changed(move |g| {
        if guard.get() {
            return;
        }
        let Some(style) = g.selected_children().first().and_then(|ch| UiStyle::ALL.get(ch.index().max(0) as usize))
        else {
            return;
        };
        if c.config.get().appearance.style != *style {
            c.config.update(|cfg| select_style(cfg, *style));
        }
    });
    form::on_config(ctx, &grid, move |g, cfg| select(g, cfg.appearance.style));
    col.append(&grid);
    let note = widgets::caption(
        "Changes shape, density and motion; colors keep following the phase. Picking one also sets the bar height and window gaps.",
    );
    note.add_css_class("mj-style-note");
    col.append(&note);
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();

    heading(&col, "Interface");
    style_picker(ctx, &col);
    group(
        &col,
        "Type",
        &[
            row(
                "Interface font",
                &form::text(ctx, 16, |c| c.appearance.ui_font.clone(), |c, v| c.appearance.ui_font = v),
                "",
            ),
            row(
                "Monospace font",
                &form::text(ctx, 16, |c| c.appearance.mono_font.clone(), |c, v| c.appearance.mono_font = v),
                "Used for numbers, keycaps and terminals.",
            ),
            row(
                "Font size",
                &form::spin(
                    ctx,
                    (7.0, 16.0, 0.5),
                    1,
                    |c| f64::from(c.appearance.font_size),
                    |c, v| c.appearance.font_size = v as f32,
                ),
                "Points. Missing fonts fall back to the system sans and mono.",
            ),
        ],
    );
    group(
        &col,
        "Transparency",
        &[row(
            "App backgrounds",
            &form::scale(
                ctx,
                (f64::from(MIN_BACKGROUND_OPACITY), 100.0, 1.0),
                |v| format!("{v:.0}%"),
                |c| f64::from(c.appearance.background_opacity),
                |c, v| c.appearance.background_opacity = v.round() as u32,
            ),
            "Terminal, Files, Monitor and Settings. Text stays solid; needs the compositor.",
        )],
    );
    group(
        &col,
        "Motion",
        &[row(
            "Animations",
            &form::switch(ctx, |c| c.appearance.animations, |c, v| c.appearance.animations = v).widget,
            "Short cross-fades between views; off switches instantly.",
        )],
    );

    heading(&col, "Time of day");

    col.append(&widgets::section("Phase"));
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .activate_on_single_click(true)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(5)
        .column_spacing(8)
        .row_spacing(8)
        .css_classes(["mj-mode-grid"])
        .build();
    let now = ctx.clock.now();
    let sched = schedule(&ctx.config.get(), &now);
    let mut cards = Vec::with_capacity(5);
    let (child, c) = card(Icon::Adaptive, "Automatic", adaptive_look(&sched, &now));
    grid.append(&child);
    cards.push(c);
    for p in Phase::ALL {
        let (child, c) = card(Icon::for_phase(p), p.label(), phase_look(&sched, p));
        grid.append(&child);
        cards.push(c);
    }
    let cards = Rc::new(cards);
    col.append(&grid);

    let guard = Rc::new(Cell::new(false));
    let select = {
        let (grid, guard) = (grid.downgrade(), guard.clone());
        move |m: AppearanceMode| {
            let Some(grid) = grid.upgrade() else { return };
            if let Some(child) = grid.child_at_index(mode_index(m) as i32) {
                guard.set(true);
                grid.select_child(&child);
                guard.set(false);
            }
        }
    };
    select(ctx.config.get().appearance.mode);
    let c = ctx.clone();
    grid.connect_selected_children_changed(move |g| {
        if guard.get() {
            return;
        }
        if let Some(child) = g.selected_children().first() {
            let m = mode_at(child.index().max(0) as usize);
            c.config.update(|cfg| cfg.appearance.mode = m);
        }
    });

    let schedule_info = widgets::caption("");
    let mut sched_rows = vec![row(
        "Transition",
        &form::spin(
            ctx,
            (0.0, 120.0, 5.0),
            0,
            |c| f64::from(c.appearance.transition_minutes),
            |c, v| c.appearance.transition_minutes = v.round() as u32,
        ),
        "Minutes each cross-fade between phases takes.",
    )];

    let lat = gtk::Entry::builder()
        .width_chars(9)
        .max_width_chars(9)
        .placeholder_text("Latitude")
        .css_classes(["mj-num"])
        .build();
    let lon = gtk::Entry::builder()
        .width_chars(9)
        .max_width_chars(9)
        .placeholder_text("Longitude")
        .css_classes(["mj-num"])
        .build();
    lat.update_property(&[gtk::accessible::Property::Label("Latitude")]);
    lon.update_property(&[gtk::accessible::Property::Label("Longitude")]);
    {
        let a = &ctx.config.get().appearance;
        lat.set_text(&coord_text(a.latitude));
        lon.set_text(&coord_text(a.longitude));
    }
    let clear = widgets::icon_button(Icon::Close, "Clear location");
    let loc_box = widgets::hbox(4);
    loc_box.append(&lat);
    loc_box.append(&lon);
    loc_box.append(&clear);
    let loc_row = row("Location", &loc_box, "");
    let loc_error = widgets::caption("");
    loc_error.add_css_class("mj-error");
    loc_error.set_visible(false);
    loc_row.append(&loc_error);
    loc_row.append(&schedule_info);
    sched_rows.push(loc_row);

    let commit = {
        let (c, lat, lon, err) = (ctx.clone(), lat.downgrade(), lon.downgrade(), loc_error.downgrade());
        Rc::new(move || {
            let (Some(lat), Some(lon), Some(err)) = (lat.upgrade(), lon.upgrade(), err.upgrade()) else { return };
            let la = parse_coord(&lat.text(), "Latitude", 90.0);
            let lo = parse_coord(&lon.text(), "Longitude", 180.0);
            for (e, r) in [(&lat, &la), (&lon, &lo)] {
                if r.is_err() { e.add_css_class("error") } else { e.remove_css_class("error") }
            }
            match (la, lo) {
                (Ok(la), Ok(lo)) => {
                    err.set_visible(false);
                    c.config.update(|cfg| {
                        cfg.appearance.latitude = la;
                        cfg.appearance.longitude = lo;
                    });
                }
                (Err(e), _) | (_, Err(e)) => {
                    err.set_text(&e);
                    err.set_visible(true);
                }
            }
        })
    };
    for e in [&lat, &lon] {
        let f = commit.clone();
        e.connect_activate(move |_| f());
        let focus = gtk::EventControllerFocus::new();
        let f = commit.clone();
        focus.connect_leave(move |_| f());
        e.add_controller(focus);
    }
    let (c, l1, l2) = (ctx.clone(), lat.downgrade(), lon.downgrade());
    clear.connect_clicked(move |_| {
        for e in [&l1, &l2].into_iter().filter_map(|w| w.upgrade()) {
            e.set_text("");
            e.remove_css_class("error");
        }
        c.config.update(|cfg| {
            cfg.appearance.latitude = None;
            cfg.appearance.longitude = None;
        });
    });
    let (l1, l2, err) = (lat.downgrade(), lon.downgrade(), loc_error.downgrade());
    form::on_config(ctx, &clear, move |clear, cfg| {
        let a = &cfg.appearance;
        clear.set_sensitive(a.latitude.is_some() || a.longitude.is_some());
        for (w, v) in [(&l1, a.latitude), (&l2, a.longitude)] {
            let Some(e) = w.upgrade() else { continue };

            if !e.has_css_class("error") && parse_coord(&e.text(), "", 180.0).ok().flatten() != v {
                e.set_text(&coord_text(v));
            }
        }
        if let Some(err) = err.upgrade().filter(|_| a.location().is_some()) {
            err.set_visible(false);
        }
    });
    {
        let a = &ctx.config.get().appearance;
        clear.set_sensitive(a.latitude.is_some() || a.longitude.is_some());
    }
    let lapse = ctx.preview.then(|| {
        let seg = Segmented::new(&[(None, "1×"), (None, "60×"), (None, "600×")]);
        seg.set_tooltips(&["Real time", "One hour per minute", "Ten hours per minute"]);
        let c = ctx.clone();
        seg.connect_selected(move |i| match i {
            0 => c.clock.reset(),
            1 => c.clock.set_scale(60.0),
            _ => c.clock.set_scale(600.0),
        });
        seg.widget.set_width_request(160);
        seg.widget.set_hexpand(false);
        seg
    });
    if let Some(seg) = &lapse {
        sched_rows.push(row(
            "Time-lapse",
            &seg.widget,
            "Preview only: runs the appearance clock faster to watch phases change.",
        ));
    }
    group(&col, "Schedule", &sched_rows);

    let refresh = {
        let (c, info, cards, lapse) = (ctx.clone(), schedule_info.downgrade(), cards.clone(), lapse.clone());
        move || {
            let Some(info) = info.upgrade() else { return };
            let cfg = c.config.get();
            let now = c.clock.now();
            let s = schedule(&cfg, &now);
            let look = adaptive_look(&s, &now);
            cards[0].thumb.set(look);
            cards[0].sub.set_text(&format!("now {}", look.state.dominant().label()));
            info.set_text(&schedule_text(&cfg, &s, &now));
            for (i, p) in Phase::ALL.into_iter().enumerate() {
                let start = s.boundaries()[p.index()].1;
                cards[i + 1].sub.set_text(&format!("from {}", hhmm(start)));
            }
            if let Some(seg) = &lapse {
                let scale = c.clock.scale();
                seg.set_selected(if c.clock.is_real() || scale <= 1.0 {
                    0
                } else if scale < 300.0 {
                    1
                } else {
                    2
                });
            }
        }
    };
    refresh();
    form::while_mapped(&col, Duration::from_secs(1), refresh.clone());
    let (c, cards_w) = (ctx.clone(), cards.clone());
    let r = refresh.clone();
    form::on_config(ctx, &grid, move |_, cfg| {
        select(cfg.appearance.mode);
        let s = schedule(cfg, &c.clock.now());
        for (i, p) in Phase::ALL.into_iter().enumerate() {
            cards_w[i + 1].thumb.set(phase_look(&s, p));
        }
    });
    form::on_config(ctx, &schedule_info, move |_, _| r());

    heading(&col, "Wallpaper");
    crate::wallpaper::build(ctx, &col);
    sw.upcast()
}

fn schedule_text(cfg: &Config, s: &DaySchedule, now: &LocalTime) -> String {
    let a = &cfg.appearance;
    let times = format!("Sunrise {} · Sunset {}", hhmm(s.sunrise), hhmm(s.sunset));
    let source = match (a.latitude, a.longitude) {
        (Some(la), Some(lo)) if solar_times(la, lo, now.day_of_year, now.utc_offset).is_none() => {
            "No sunrise or sunset at this latitude today; using fixed times."
        }
        (Some(_), Some(_)) => "Computed for this location today.",
        (None, None) => "No location set; using fixed times.",
        _ => "Set both latitude and longitude for solar times.",
    };
    let next = match a.mode {
        AppearanceMode::Adaptive => {
            let (p, at) = s.next_change(now.minute_of_day());
            format!(" Next: {} at {}.", p.label(), hhmm(at))
        }
        AppearanceMode::Fixed(p) => format!(" Pinned to {}.", p.label()),
    };
    format!("{times}. {source}{next}")
}

#[cfg(test)]
mod tests {
    use mojave_core::wallpaper::{Scaling, SceneId, WallpaperSource};

    use super::*;

    #[test]
    fn coords() {
        assert_eq!(parse_coord("", "Latitude", 90.0), Ok(None));
        assert_eq!(parse_coord(" 35.5 ", "Latitude", 90.0), Ok(Some(35.5)));
        assert_eq!(parse_coord("-180", "Longitude", 180.0), Ok(Some(-180.0)));
        assert!(parse_coord("91", "Latitude", 90.0).is_err());
        assert!(parse_coord("north", "Latitude", 90.0).is_err());
        assert!(parse_coord("NaN", "Latitude", 90.0).is_err());
    }

    #[test]
    fn mode_indices_round_trip() {
        for i in 0..5 {
            assert_eq!(mode_index(mode_at(i)), i);
        }
    }

    #[test]
    fn style_change_leaves_wallpaper_untouched() {
        let mut cfg = Config::default();
        cfg.wallpaper.source = WallpaperSource::Scene(SceneId::CliffVillageSea);
        cfg.wallpaper.scaling = Scaling::Tile;
        cfg.wallpaper.fps = 9;
        let before = cfg.wallpaper.clone();
        for style in UiStyle::ALL {
            select_style(&mut cfg, style);
            assert_eq!(cfg.appearance.style, style);
            assert_eq!(cfg.wallpaper, before);
        }
    }
}
