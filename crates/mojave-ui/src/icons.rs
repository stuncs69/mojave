use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

use gtk::cairo::{Context, LineCap, LineJoin, Operator};
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::style::Stroke;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Mojave,
    Search,
    Wifi(u8),
    WifiOff,
    Ethernet,
    Volume(u8),
    Muted,
    Brightness,
    Battery { level: u8, charging: bool },
    Cpu,
    Memory,
    Disk,
    Network,
    Bell,
    BellOff,
    Gear,
    Folder,
    File,
    Document,
    Image,
    Home,
    Download,
    Terminal,
    Monitor,
    Power,
    Lock,
    Sleep,
    Restart,
    Logout,
    Close,
    Plus,
    Minus,
    Back,
    Forward,
    Up,
    ChevronDown,
    ChevronRight,
    Apps,
    Dawn,
    Daylight,
    Dusk,
    Night,
    Adaptive,
    Keyboard,
    Tiles,
    Display,
    Check,
    Trash,
    Refresh,
    Eye,
    Sliders,
    Info,
    Warning,
    Clock,
    Eject,
}

impl Icon {
    pub fn from_name(name: &str) -> Icon {
        match name {
            "mojave" => Icon::Mojave,
            "battery" | "battery-low" => Icon::Battery { level: 15, charging: false },
            "battery-charging" => Icon::Battery { level: 60, charging: true },
            "wifi" | "network-wireless" => Icon::Wifi(3),
            "wifi-off" => Icon::WifiOff,
            "ethernet" | "network-wired" => Icon::Ethernet,
            "network" => Icon::Network,
            "volume" | "audio" => Icon::Volume(3),
            "muted" => Icon::Muted,
            "bell" => Icon::Bell,
            "dnd" => Icon::BellOff,
            "settings" | "gear" => Icon::Gear,
            "folder" => Icon::Folder,
            "file" => Icon::File,
            "document" => Icon::Document,
            "image" => Icon::Image,
            "download" => Icon::Download,
            "terminal" => Icon::Terminal,
            "monitor" | "cpu" => Icon::Monitor,
            "power" => Icon::Power,
            "lock" => Icon::Lock,
            "sleep" | "suspend" => Icon::Sleep,
            "display" => Icon::Display,
            "keyboard" => Icon::Keyboard,
            "warning" | "dialog-warning" => Icon::Warning,
            "dawn" => Icon::Dawn,
            "daylight" => Icon::Daylight,
            "dusk" => Icon::Dusk,
            "night" => Icon::Night,
            "clock" => Icon::Clock,
            "trash" => Icon::Trash,
            "eject" | "media-eject" => Icon::Eject,
            _ => Icon::Info,
        }
    }

    pub fn for_phase(phase: mojave_core::Phase) -> Icon {
        match phase {
            mojave_core::Phase::Dawn => Icon::Dawn,
            mojave_core::Phase::Daylight => Icon::Daylight,
            mojave_core::Phase::Dusk => Icon::Dusk,
            mojave_core::Phase::Night => Icon::Night,
        }
    }

    pub fn battery(percent: f32, charging: bool) -> Icon {
        Icon::Battery { level: percent.clamp(0.0, 100.0) as u8, charging }
    }

    pub fn volume(volume: f32, muted: bool) -> Icon {
        if muted || volume <= 0.0 { Icon::Muted } else { Icon::Volume(((volume * 3.0).ceil() as u8).clamp(1, 3)) }
    }

    pub fn wifi(signal: Option<u8>) -> Icon {
        match signal {
            Some(s) => Icon::Wifi(match s {
                0..=30 => 1,
                31..=60 => 2,
                _ => 3,
            }),
            None => Icon::WifiOff,
        }
    }
}

fn pen(style: UiStyle) -> (f64, LineCap, LineJoin) {
    let p = style.metrics().icons;
    let cap = match p.cap {
        Stroke::Butt => LineCap::Butt,
        Stroke::Square => LineCap::Square,
        Stroke::Round => LineCap::Round,
    };
    (f64::from(p.stroke_milli_px) / 1000.0, cap, if p.round_join { LineJoin::Round } else { LineJoin::Miter })
}

fn line(cr: &Context, pts: &[(f64, f64)]) {
    if let Some((&(x, y), rest)) = pts.split_first() {
        cr.move_to(x, y);
        for &(x, y) in rest {
            cr.line_to(x, y);
        }
    }
}

fn closed(cr: &Context, pts: &[(f64, f64)]) {
    line(cr, pts);
    cr.close_path();
}

fn circle(cr: &Context, x: f64, y: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x, y, r, 0.0, 2.0 * PI);
}

fn rays(cr: &Context, cx: f64, cy: f64, r0: f64, r1: f64, angles: &[f64]) {
    for a in angles {
        let (s, c) = a.to_radians().sin_cos();
        cr.move_to(cx + c * r0, cy + s * r0);
        cr.line_to(cx + c * r1, cy + s * r1);
    }
}

fn arrow_head(cr: &Context, tip: (f64, f64), dir: (f64, f64)) {
    let (dx, dy) = dir;
    let (px, py) = (-dy, dx);
    line(
        cr,
        &[
            (tip.0 - 3.0 * dx + 3.0 * px, tip.1 - 3.0 * dy + 3.0 * py),
            tip,
            (tip.0 - 3.0 * dx - 3.0 * px, tip.1 - 3.0 * dy - 3.0 * py),
        ],
    );
}

pub fn draw(cr: &Context, icon: Icon, size: f64) {
    let _ = cr.save();
    let s = size / 16.0;
    cr.scale(s, s);

    let (width, cap, join) = pen(crate::widgets::current_style());
    cr.set_line_width(width.max(1.0 / s));
    cr.set_line_cap(cap);
    cr.set_line_join(join);
    let stroke = |cr: &Context| {
        let _ = cr.stroke();
    };
    let fill = |cr: &Context| {
        let _ = cr.fill();
    };
    match icon {
        Icon::Mojave => {
            closed(cr, &[(2.0, 12.0), (5.0, 5.5), (11.0, 5.5), (14.0, 12.0)]);
            fill(cr);
            line(cr, &[(0.5, 13.9), (15.5, 13.9)]);
            stroke(cr);
        }
        Icon::Search => {
            circle(cr, 6.75, 6.75, 4.25);
            stroke(cr);
            line(cr, &[(9.9, 9.9), (14.0, 14.0)]);
            cr.set_line_width(1.75);
            stroke(cr);
        }
        Icon::Wifi(_) | Icon::WifiOff => {
            let level = if let Icon::Wifi(l) = icon { l.min(3) } else { 0 };
            circle(cr, 8.0, 12.75, 1.1);
            fill(cr);
            for (i, r) in [4.0, 7.0, 10.0].into_iter().enumerate() {
                cr.new_sub_path();
                cr.arc(8.0, 12.75, r, -0.75 * PI, -0.25 * PI);
                let _ = cr.save();
                if i as u8 >= level {
                    cr.push_group();
                    let _ = cr.stroke();
                    let _ = cr.pop_group_to_source();
                    let _ = cr.paint_with_alpha(0.3);
                } else {
                    let _ = cr.stroke();
                }
                let _ = cr.restore();
            }
            if icon == Icon::WifiOff {
                line(cr, &[(2.5, 2.5), (13.5, 13.5)]);
                stroke(cr);
            }
        }
        Icon::Ethernet => {
            cr.rectangle(4.5, 2.5, 7.0, 6.5);
            stroke(cr);
            line(cr, &[(8.0, 9.0), (8.0, 13.0)]);
            line(cr, &[(3.0, 13.5), (13.0, 13.5)]);
            line(cr, &[(6.5, 4.5), (6.5, 6.0)]);
            line(cr, &[(9.5, 4.5), (9.5, 6.0)]);
            stroke(cr);
        }
        Icon::Volume(_) | Icon::Muted => {
            closed(cr, &[(1.5, 6.0), (4.5, 6.0), (8.5, 2.5), (8.5, 13.5), (4.5, 10.0), (1.5, 10.0)]);
            fill(cr);
            match icon {
                Icon::Volume(level) => {
                    for r in [2.75, 5.0, 7.25].into_iter().take(level.clamp(1, 3) as usize) {
                        cr.new_sub_path();
                        cr.arc(8.5, 8.0, r, -0.3 * PI, 0.3 * PI);
                    }
                    stroke(cr);
                }
                _ => {
                    line(cr, &[(10.5, 5.5), (15.0, 10.5)]);
                    line(cr, &[(15.0, 5.5), (10.5, 10.5)]);
                    stroke(cr);
                }
            }
        }
        Icon::Brightness | Icon::Daylight => {
            circle(cr, 8.0, 8.0, 3.0);
            if icon == Icon::Brightness {
                fill(cr)
            } else {
                stroke(cr)
            }
            rays(cr, 8.0, 8.0, 5.0, 7.0, &[0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0]);
            stroke(cr);
        }
        Icon::Battery { level, charging } => {
            cr.rectangle(1.5, 4.5, 12.0, 7.0);
            stroke(cr);
            cr.rectangle(13.5, 6.5, 1.75, 3.0);
            fill(cr);
            let w = 9.0 * f64::from(level.min(100)) / 100.0;
            cr.rectangle(3.0, 6.0, w.max(0.75), 4.0);
            fill(cr);
            if charging {
                let _ = cr.save();
                cr.set_operator(Operator::Clear);
                closed(cr, &[(8.6, 4.2), (5.6, 8.4), (7.9, 8.4), (7.0, 11.8), (10.4, 7.4), (8.0, 7.4)]);
                fill(cr);
                let _ = cr.restore();
                closed(cr, &[(8.6, 5.2), (6.4, 8.0), (8.4, 8.0), (7.8, 10.6), (9.8, 7.8), (7.9, 7.8)]);
                fill(cr);
            }
        }
        Icon::Cpu => {
            cr.rectangle(4.0, 4.0, 8.0, 8.0);
            stroke(cr);
            cr.rectangle(6.25, 6.25, 3.5, 3.5);
            fill(cr);
            for p in [6.0, 8.0, 10.0] {
                line(cr, &[(p, 1.5), (p, 4.0)]);
                line(cr, &[(p, 12.0), (p, 14.5)]);
                line(cr, &[(1.5, p), (4.0, p)]);
                line(cr, &[(12.0, p), (14.5, p)]);
            }
            stroke(cr);
        }
        Icon::Memory => {
            cr.rectangle(1.5, 4.5, 13.0, 6.5);
            stroke(cr);
            for x in [3.5, 7.0, 10.5] {
                cr.rectangle(x, 6.5, 2.0, 2.5);
            }
            fill(cr);
            for x in [3.5, 6.0, 8.5, 11.0, 13.0] {
                line(cr, &[(x, 11.0), (x, 13.0)]);
            }
            stroke(cr);
        }
        Icon::Disk => {
            cr.rectangle(2.0, 3.0, 12.0, 10.0);
            line(cr, &[(2.0, 9.25), (14.0, 9.25)]);
            stroke(cr);
            circle(cr, 11.5, 11.2, 0.8);
            fill(cr);
        }
        Icon::Network => {
            line(cr, &[(5.0, 14.0), (5.0, 2.5)]);
            arrow_head(cr, (5.0, 2.5), (0.0, -1.0));
            line(cr, &[(11.0, 2.0), (11.0, 13.5)]);
            arrow_head(cr, (11.0, 13.5), (0.0, 1.0));
            stroke(cr);
        }
        Icon::Bell | Icon::BellOff => {
            cr.new_sub_path();
            cr.arc(8.0, 7.0, 4.0, PI, 2.0 * PI);
            line(cr, &[(12.0, 7.0), (12.0, 11.0)]);
            cr.move_to(4.0, 7.0);
            cr.line_to(4.0, 11.0);
            line(cr, &[(2.0, 11.25), (14.0, 11.25)]);
            line(cr, &[(6.5, 13.5), (9.5, 13.5)]);
            line(cr, &[(8.0, 1.5), (8.0, 3.0)]);
            stroke(cr);
            if icon == Icon::BellOff {
                line(cr, &[(2.0, 2.0), (14.0, 14.0)]);
                stroke(cr);
            }
        }
        Icon::Gear => {
            circle(cr, 8.0, 8.0, 2.0);
            circle(cr, 8.0, 8.0, 4.75);
            stroke(cr);
            cr.set_line_width(2.2);
            rays(cr, 8.0, 8.0, 4.75, 6.9, &[0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0]);
            stroke(cr);
        }
        Icon::Folder => {
            closed(cr, &[(1.5, 3.5), (6.0, 3.5), (7.5, 5.0), (14.5, 5.0), (14.5, 12.5), (1.5, 12.5)]);
            stroke(cr);
            line(cr, &[(1.5, 7.0), (14.5, 7.0)]);
            stroke(cr);
        }
        Icon::File | Icon::Document | Icon::Image => {
            closed(cr, &[(3.5, 1.5), (9.5, 1.5), (12.5, 4.5), (12.5, 14.5), (3.5, 14.5)]);
            line(cr, &[(9.5, 1.5), (9.5, 4.5), (12.5, 4.5)]);
            stroke(cr);
            match icon {
                Icon::Document => {
                    for y in [7.5, 10.0, 12.5] {
                        line(cr, &[(5.5, y), (10.5, y)]);
                    }
                    stroke(cr);
                }
                Icon::Image => {
                    closed(cr, &[(4.5, 13.5), (7.0, 9.0), (9.0, 11.5), (10.0, 10.0), (11.5, 13.5)]);
                    fill(cr);
                    circle(cr, 9.5, 7.0, 1.0);
                    fill(cr);
                }
                _ => {}
            }
        }
        Icon::Home => {
            line(cr, &[(1.5, 8.0), (8.0, 2.25), (14.5, 8.0)]);
            line(cr, &[(3.5, 6.5), (3.5, 13.5), (12.5, 13.5), (12.5, 6.5)]);
            line(cr, &[(6.75, 13.5), (6.75, 9.5), (9.25, 9.5), (9.25, 13.5)]);
            stroke(cr);
        }
        Icon::Download => {
            line(cr, &[(8.0, 1.5), (8.0, 10.0)]);
            arrow_head(cr, (8.0, 10.0), (0.0, 1.0));
            line(cr, &[(2.5, 10.5), (2.5, 13.5), (13.5, 13.5), (13.5, 10.5)]);
            stroke(cr);
        }
        Icon::Terminal => {
            cr.rectangle(1.5, 2.5, 13.0, 11.0);
            line(cr, &[(4.0, 6.0), (6.5, 8.0), (4.0, 10.0)]);
            line(cr, &[(8.0, 10.5), (12.0, 10.5)]);
            stroke(cr);
        }
        Icon::Monitor => {
            line(cr, &[(1.0, 11.0), (4.5, 11.0), (6.5, 4.0), (9.0, 13.0), (11.0, 8.0), (15.0, 8.0)]);
            stroke(cr);
        }
        Icon::Power => {
            cr.new_sub_path();
            cr.arc(8.0, 8.75, 5.25, -0.33 * PI, 1.33 * PI);
            stroke(cr);
            line(cr, &[(8.0, 1.5), (8.0, 8.0)]);
            stroke(cr);
        }
        Icon::Lock => {
            cr.new_sub_path();
            cr.arc(8.0, 6.0, 3.0, PI, 2.0 * PI);
            cr.move_to(5.0, 6.0);
            cr.line_to(5.0, 7.5);
            cr.move_to(11.0, 6.0);
            cr.line_to(11.0, 7.5);
            cr.rectangle(3.5, 7.5, 9.0, 6.5);
            stroke(cr);
            line(cr, &[(8.0, 9.75), (8.0, 11.75)]);
            stroke(cr);
        }
        Icon::Sleep | Icon::Night => {
            cr.push_group();
            circle(cr, 7.5, 8.5, 5.5);
            fill(cr);
            cr.set_operator(Operator::Clear);
            circle(cr, 10.5, 5.75, 4.75);
            fill(cr);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint();
            if icon == Icon::Night {
                circle(cr, 12.5, 11.5, 0.75);
                circle(cr, 13.5, 2.5, 0.6);
                fill(cr);
            }
        }
        Icon::Restart | Icon::Refresh => {
            cr.new_sub_path();
            cr.arc(8.0, 8.0, 5.25, -0.4 * PI, 1.35 * PI);
            stroke(cr);
            let end = (8.0 + 5.25 * (-0.4 * PI).cos(), 8.0 + 5.25 * (-0.4 * PI).sin());
            arrow_head(cr, end, (0.9, 0.45));
            stroke(cr);
        }
        Icon::Logout => {
            line(cr, &[(9.0, 2.5), (2.5, 2.5), (2.5, 13.5), (9.0, 13.5)]);
            line(cr, &[(6.0, 8.0), (14.5, 8.0)]);
            arrow_head(cr, (14.5, 8.0), (1.0, 0.0));
            stroke(cr);
        }
        Icon::Close => {
            line(cr, &[(4.0, 4.0), (12.0, 12.0)]);
            line(cr, &[(12.0, 4.0), (4.0, 12.0)]);
            stroke(cr);
        }
        Icon::Plus | Icon::Minus => {
            line(cr, &[(3.0, 8.0), (13.0, 8.0)]);
            if icon == Icon::Plus {
                line(cr, &[(8.0, 3.0), (8.0, 13.0)]);
            }
            stroke(cr);
        }
        Icon::Back | Icon::Forward | Icon::Up => {
            let (from, to, dir) = match icon {
                Icon::Back => ((13.5, 8.0), (2.5, 8.0), (-1.0, 0.0)),
                Icon::Forward => ((2.5, 8.0), (13.5, 8.0), (1.0, 0.0)),
                _ => ((8.0, 13.5), (8.0, 2.5), (0.0, -1.0)),
            };
            line(cr, &[from, to]);
            arrow_head(cr, to, dir);
            stroke(cr);
        }
        Icon::ChevronDown => {
            line(cr, &[(3.5, 6.0), (8.0, 10.5), (12.5, 6.0)]);
            stroke(cr);
        }
        Icon::ChevronRight => {
            line(cr, &[(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)]);
            stroke(cr);
        }
        Icon::Apps => {
            for y in [2.0, 6.75, 11.5] {
                for x in [2.0, 6.75, 11.5] {
                    cr.rectangle(x, y, 2.75, 2.75);
                }
            }
            fill(cr);
        }
        Icon::Dawn | Icon::Dusk => {
            line(cr, &[(1.0, 11.5), (15.0, 11.5)]);
            stroke(cr);
            cr.new_sub_path();
            cr.arc(8.0, 11.5, 4.0, PI, 2.0 * PI);
            cr.close_path();
            if icon == Icon::Dusk {
                fill(cr);
                line(cr, &[(4.0, 14.0), (12.0, 14.0)]);
                stroke(cr);
            } else {
                stroke(cr);
                rays(cr, 8.0, 11.5, 5.75, 7.75, &[-150.0, -90.0, -30.0]);
                stroke(cr);
            }
        }
        Icon::Adaptive => {
            circle(cr, 8.0, 8.0, 5.75);
            stroke(cr);
            cr.new_sub_path();
            cr.arc(8.0, 8.0, 5.75, -0.5 * PI, 0.5 * PI);
            cr.close_path();
            fill(cr);
        }
        Icon::Keyboard => {
            cr.rectangle(1.5, 4.0, 13.0, 8.5);
            stroke(cr);
            for x in [3.5, 6.0, 8.5, 11.0] {
                cr.rectangle(x, 6.0, 1.5, 1.5);
            }
            fill(cr);
            line(cr, &[(5.0, 10.0), (11.0, 10.0)]);
            stroke(cr);
        }
        Icon::Tiles => {
            cr.rectangle(1.5, 2.5, 13.0, 11.0);
            line(cr, &[(8.0, 2.5), (8.0, 13.5)]);
            line(cr, &[(8.0, 8.0), (14.5, 8.0)]);
            stroke(cr);
        }
        Icon::Display => {
            cr.rectangle(1.5, 2.5, 13.0, 8.5);
            line(cr, &[(8.0, 11.0), (8.0, 13.5)]);
            line(cr, &[(5.0, 13.75), (11.0, 13.75)]);
            stroke(cr);
        }
        Icon::Check => {
            line(cr, &[(2.5, 8.5), (6.25, 12.0), (13.5, 4.0)]);
            cr.set_line_width(1.6);
            stroke(cr);
        }
        Icon::Trash => {
            line(cr, &[(2.0, 4.0), (14.0, 4.0)]);
            line(cr, &[(6.0, 4.0), (6.0, 2.0), (10.0, 2.0), (10.0, 4.0)]);
            line(cr, &[(3.5, 4.0), (4.5, 14.25), (11.5, 14.25), (12.5, 4.0)]);
            line(cr, &[(6.75, 6.75), (6.75, 11.5)]);
            line(cr, &[(9.25, 6.75), (9.25, 11.5)]);
            stroke(cr);
        }
        Icon::Eye => {
            cr.move_to(1.0, 8.0);
            cr.curve_to(4.0, 3.0, 12.0, 3.0, 15.0, 8.0);
            cr.curve_to(12.0, 13.0, 4.0, 13.0, 1.0, 8.0);
            cr.close_path();
            stroke(cr);
            circle(cr, 8.0, 8.0, 2.0);
            fill(cr);
        }
        Icon::Sliders => {
            for (y, knob) in [(4.0, 10.5), (8.0, 4.5), (12.0, 8.5)] {
                line(cr, &[(1.5, y), (14.5, y)]);
                stroke(cr);
                cr.rectangle(knob - 1.25, y - 2.0, 2.5, 4.0);
                fill(cr);
            }
        }
        Icon::Info | Icon::Warning => {
            if icon == Icon::Info {
                circle(cr, 8.0, 8.0, 6.25);
                stroke(cr);
                line(cr, &[(8.0, 7.0), (8.0, 11.75)]);
                stroke(cr);
                circle(cr, 8.0, 4.75, 0.9);
                fill(cr);
            } else {
                closed(cr, &[(8.0, 1.75), (14.75, 13.75), (1.25, 13.75)]);
                stroke(cr);
                line(cr, &[(8.0, 6.0), (8.0, 9.75)]);
                stroke(cr);
                circle(cr, 8.0, 11.75, 0.85);
                fill(cr);
            }
        }
        Icon::Clock => {
            circle(cr, 8.0, 8.0, 6.25);
            line(cr, &[(8.0, 4.0), (8.0, 8.0), (11.0, 9.75)]);
            stroke(cr);
        }
        Icon::Eject => {
            line(cr, &[(2.5, 9.5), (8.0, 3.0), (13.5, 9.5), (2.5, 9.5)]);
            line(cr, &[(2.5, 12.75), (13.5, 12.75)]);
            stroke(cr);
        }
    }
    let _ = cr.restore();
}

#[derive(Clone)]
pub struct IconView {
    pub widget: gtk::DrawingArea,
    icon: Rc<Cell<Icon>>,
}

impl IconView {
    pub fn new(icon: Icon, size: i32) -> Self {
        Self::build(icon, size, false)
    }

    pub fn decorative(icon: Icon, size: i32) -> Self {
        Self::build(icon, size, true)
    }

    fn build(icon: Icon, size: i32, decorative: bool) -> Self {
        let cell = Rc::new(Cell::new(icon));
        let widget = gtk::DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .css_classes(["mj-icon"])
            .can_target(false)
            .build();
        let c = cell.clone();
        widget.set_draw_func(move |area, cr, w, h| {
            let col = area.color();
            cr.set_source_rgba(col.red().into(), col.green().into(), col.blue().into(), col.alpha().into());
            let s = f64::from(w.min(h));
            cr.translate((f64::from(w) - s) / 2.0, (f64::from(h) - s) / 2.0);
            draw(cr, c.get(), s);
        });
        crate::widgets::follow_style(&widget, move |w, style| {
            let policy = style.metrics().icons;
            let px = policy.scaled(size);
            w.set_content_width(px);
            w.set_content_height(px);
            if decorative {
                w.set_visible(policy.decorative);
            }
            w.queue_draw();
        });
        Self { widget, icon: cell }
    }

    pub fn set(&self, icon: Icon) {
        if self.icon.get() != icon {
            self.icon.set(icon);
            self.widget.queue_draw();
        }
    }

    pub fn get(&self) -> Icon {
        self.icon.get()
    }
}

pub fn icon(icon: Icon, size: i32) -> gtk::DrawingArea {
    IconView::new(icon, size).widget
}
