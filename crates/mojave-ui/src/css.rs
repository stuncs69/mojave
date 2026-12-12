use std::fmt::Write;

use mojave_core::UiStyle;
use mojave_core::style::{Focus, Metrics, Selection, Shadow, Surface};

const BEVEL_RAISED: &str = "inset 1px 1px @mj_bevel_hi, inset -1px -1px @mj_bevel_lo";
const BEVEL_SUNKEN: &str = "inset 1px 1px @mj_bevel_lo, inset -1px -1px @mj_bevel_hi";

fn px(v: u32) -> String {
    if v == 0 { "0".into() } else { format!("{v}px") }
}

fn signed_px(v: i32) -> String {
    if v == 0 { "0".into() } else { format!("{v}px") }
}

fn em(pct: u32) -> String {
    format!("{:.2}em", f64::from(pct) / 100.0)
}

fn ms(v: u32) -> String {
    format!("{v}ms")
}

fn shadow_value(s: Shadow) -> String {
    let colour = if s.strength_pct == 100 {
        "@mj_shadow".to_string()
    } else {
        format!("alpha(@mj_shadow, {:.2})", f64::from(s.strength_pct) / 100.0)
    };
    format!("{} {} {} {} {colour}", signed_px(s.x), signed_px(s.y), px(s.blur), signed_px(s.spread))
}

fn layered(bevel: Option<&str>, shadow: Option<Shadow>) -> String {
    match (bevel, shadow) {
        (None, None) => "none".into(),
        (Some(b), None) => b.into(),
        (None, Some(s)) => shadow_value(s),
        (Some(b), Some(s)) => format!("{b}, {}", shadow_value(s)),
    }
}

fn focus_decls(focus: Focus, inset: bool) -> String {
    match focus {
        Focus::Ring { width, offset } => {
            let offset = if inset { -(width as i32) } else { offset };
            format!("outline: {} solid @mj_accent; outline-offset: {};", px(width), signed_px(offset))
        }
        Focus::Dotted { offset } => format!("outline: 1px dotted @mj_fg; outline-offset: {};", signed_px(offset)),
        Focus::Invert => "outline: none; background-color: @mj_fg; color: @mj_surface;".into(),
    }
}

fn selection_decls(selection: Selection) -> &'static str {
    match selection {
        Selection::Tint => "background-color: @mj_accent_soft; color: @mj_fg;",
        Selection::Accent => "background-color: @mj_accent; color: @mj_accent_fg;",
        Selection::Invert => "background-color: @mj_fg; color: @mj_surface;",
    }
}

fn selection_dim(selection: Selection) -> &'static str {
    match selection {
        Selection::Tint => "@mj_fg_muted",
        Selection::Accent => "alpha(@mj_accent_fg, 0.8)",
        Selection::Invert => "@mj_surface",
    }
}

fn selection_icon(selection: Selection) -> &'static str {
    match selection {
        Selection::Tint => "@mj_accent",
        Selection::Accent => "@mj_accent_fg",
        Selection::Invert => "@mj_surface",
    }
}

pub fn variables(m: &Metrics, animations: bool) -> Vec<(&'static str, String)> {
    let raised = (m.surface == Surface::Bevel).then_some(BEVEL_RAISED);
    let sunken = (m.surface == Surface::Bevel).then_some(BEVEL_SUNKEN);
    let fast = m.fast_ms(animations);
    let ease = m.animation.easing;
    let transition = if fast == 0 {
        "transition: none;".to_string()
    } else {
        let t = |p: &str| format!("{p} {} {ease}", ms(fast));
        format!("transition: {}, {}, {}, {};", t("background-color"), t("border-color"), t("color"), t("box-shadow"))
    };
    let s = &m.size;
    let scale_pad = s.thumb_height.saturating_sub(s.track).div_ceil(2);
    let mut v: Vec<(&'static str, String)> = vec![
        ("sp_xs", px(m.space.xs)),
        ("sp_sm", px(m.space.sm)),
        ("sp_md", px(m.space.md)),
        ("sp_lg", px(m.space.lg)),
        ("sp_xl", px(m.space.xl)),
        ("sp_xxl", px(m.space.xxl)),
        ("r_small", px(m.radius.small)),
        ("r_control", px(m.radius.control)),
        ("r_card", px(m.radius.card)),
        ("r_panel", px(m.radius.panel)),
        ("r_track", px(m.radius.track)),
        ("r_round", px(m.radius.round)),
        ("bd_divider", px(m.border.divider)),
        ("bd_control", px(m.border.control)),
        ("bd_card", px(m.border.card)),
        ("bd_float", px(m.border.float)),
        ("w_regular", m.type_scale.weights.regular.to_string()),
        ("w_emphasis", m.type_scale.weights.emphasis.to_string()),
        ("w_heading", m.type_scale.weights.heading.to_string()),
        ("w_display", m.type_scale.weights.display.to_string()),
        ("fs_caption", em(m.type_scale.caption_pct)),
        ("fs_small", em(m.type_scale.small_pct)),
        ("fs_title", em(m.type_scale.title_pct)),
        ("fs_big", em(m.type_scale.big_pct)),
        ("tracking_title", format!("{:.3}em", f64::from(m.type_scale.title_tracking_milli_em) / 1000.0)),
        ("h_control", px(m.control_height)),
        ("h_compact", px(s.compact)),
        ("h_segment", px(m.control_height.saturating_sub(6))),
        ("h_row", px(s.row)),
        ("h_list", px(s.list_row)),
        ("h_menu", px(s.menu_row)),
        ("h_toolbar", px(s.toolbar)),
        ("h_status", px(s.statusline)),
        ("h_header", px(s.header)),
        ("h_tile", px(s.tile)),
        ("pad_control", px(s.control_pad)),
        ("pad_field", px(s.field_pad)),
        ("check", px(s.check)),
        ("sw_w", px(s.switch.width)),
        ("sw_h", px(s.switch.height)),
        ("sw_tw", px(s.switch.thumb_width)),
        ("sw_th", px(s.switch.thumb_height)),
        ("sw_inset", px(s.switch.inset)),
        ("track", px(s.track)),
        ("thumb_w", px(s.thumb_width)),
        ("thumb_h", px(s.thumb_height)),
        ("scale_pad", px(scale_pad)),
        ("meter", px(s.meter)),
        ("scrollbar", px(s.scrollbar)),
        ("tt_pad_y", px(s.tooltip_pad_y)),
        ("tt_pad_x", px(s.tooltip_pad_x)),
        ("popover_pad", px(s.popover_pad)),
        ("card_pad_y", px(s.card_pad_y)),
        ("card_pad_x", px(s.card_pad_x)),
        ("page_pad_y", px(s.page_pad_y)),
        ("page_pad_x", px(s.page_pad_x)),
        ("dialog_w", px(s.dialog_width)),
        ("bevel_raised", raised.unwrap_or("none").into()),
        ("bevel_sunken", sunken.unwrap_or("none").into()),
        ("box_card", layered(None, m.elevation.card)),
        ("box_float", layered(raised, m.elevation.float)),
        ("box_window", layered(None, m.elevation.window)),
        ("focus", focus_decls(m.focus, false)),
        ("focus_inset", focus_decls(m.focus, true)),
        ("sel", selection_decls(m.selection).into()),
        ("sel_dim", selection_dim(m.selection).into()),
        ("sel_icon", selection_icon(m.selection).into()),
        ("transition", transition),
        (
            "motion_off",
            if fast == 0 { "transition-duration: 0ms; animation-duration: 0ms;".into() } else { String::new() },
        ),
        ("dur_fast", ms(fast)),
        ("dur_reveal", ms(m.reveal_ms(animations))),
        ("ease", ease.into()),
    ];
    v.sort_unstable_by_key(|(k, _)| *k);
    v
}

pub fn expand(template: &str, vars: &[(&'static str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + template.len() / 4);
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let len =
            tail.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(tail.len());
        let name = &tail[..len];
        match vars.binary_search_by_key(&name, |(k, _)| k) {
            Ok(i) => out.push_str(&vars[i].1),
            Err(_) => {
                let _ = write!(out, "${name}");
            }
        }
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

pub fn unresolved(css: &str) -> Option<&str> {
    let at = css.find('$')?;
    let tail = &css[at + 1..];
    let len = tail.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(tail.len());
    Some(&tail[..len])
}

pub struct Sheet {
    pub name: &'static str,
    pub base: &'static str,
    pub layers: &'static [(UiStyle, &'static str)],
}

impl Sheet {
    pub fn css(&self, style: UiStyle, animations: bool) -> String {
        let mut raw = String::from(self.base);
        if let Some((_, layer)) = self.layers.iter().find(|(s, _)| *s == style) {
            raw.push('\n');
            raw.push_str(layer);
        }
        expand(&raw, &variables(&style.metrics(), animations))
    }
}

const BASE: &str = include_str!("style.css");
const LAYERS: &[(UiStyle, &str)] = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

pub const SHARED: Sheet = Sheet { name: "mojave-ui", base: BASE, layers: LAYERS };

pub fn translucency(alpha: f32, composited: bool) -> String {
    if alpha >= 1.0 {
        return String::new();
    }
    let a = format!("{alpha:.2}");
    let scopes: &[&str] = if composited { &["window.mojave.mj-app", ".mj-window"] } else { &[".mj-window"] };
    let within = |parts: &[&str]| {
        let mut v = Vec::new();
        for scope in scopes {
            v.extend(parts.iter().map(|p| format!("{scope} {p}")));
        }
        v.join(",\n")
    };
    let mut s = String::new();
    if composited {
        let _ = writeln!(
            s,
            "window.mojave.mj-app,\nwindow.mojave.mj-app.background {{ background-color: alpha(@mj_bg, {a}); }}"
        );
    }
    let _ = writeln!(s, ".mj-window {{ background-color: alpha(@mj_surface, {a}); }}");
    let _ = writeln!(s, "{} {{ background-color: alpha(@mj_sidebar, {a}); }}", within(&[".mj-sidebar"]));
    let _ =
        writeln!(s, "{} {{ background-color: alpha(@mj_surface, {a}); }}", within(&[".mj-toolbar", ".mj-statusline"]));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_replaces_whole_names_only() {
        let vars = vec![("sp_l", "1px".to_string()), ("sp_lg", "12px".to_string())];
        assert_eq!(expand("a { padding: $sp_lg $sp_l; }", &vars), "a { padding: 12px 1px; }");
        assert_eq!(expand("$unknown", &vars), "$unknown");
        assert_eq!(unresolved("x $unknown y"), Some("unknown"));
        assert_eq!(unresolved("x"), None);
    }

    #[test]
    fn shared_sheet_resolves_every_token_for_every_style() {
        for style in UiStyle::ALL {
            for animations in [true, false] {
                let css = SHARED.css(style, animations);
                assert_eq!(unresolved(&css), None, "{style:?}");
                assert!(css.contains(".mj-card"));
            }
        }
    }

    #[test]
    fn generated_css_is_deterministic_and_differs_per_style() {
        let all: Vec<String> = UiStyle::ALL.iter().map(|s| SHARED.css(*s, true)).collect();
        for (i, a) in all.iter().enumerate() {
            assert_eq!(*a, SHARED.css(UiStyle::ALL[i], true));
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn geometry_follows_the_style_tokens() {
        let css = |s: UiStyle| SHARED.css(s, true);
        assert!(css(UiStyle::Soft).contains("min-height: 36px"));
        assert!(css(UiStyle::Console).contains("min-height: 20px"));
        assert!(css(UiStyle::Classic).contains("inset 1px 1px @mj_bevel_hi"));
        assert!(!css(UiStyle::Modern).contains("inset 1px 1px @mj_bevel_hi, inset"));
    }

    #[test]
    fn animations_off_removes_every_transition() {
        for style in UiStyle::ALL {
            let css = SHARED.css(style, false);
            assert!(!css.contains("ms ease") && !css.contains("ms cubic") && !css.contains("ms linear"));
        }
        let modern = SHARED.css(UiStyle::Modern, true);
        assert!(modern.contains("transition: background-color 120ms ease-out"));
        let still = |s: UiStyle| SHARED.css(s, true).contains("transition: none;");
        assert!(still(UiStyle::Classic) && still(UiStyle::Console));
        assert!(!still(UiStyle::Soft));
    }

    #[test]
    fn variables_are_sorted_for_lookup() {
        for style in UiStyle::ALL {
            let v = variables(&style.metrics(), true);
            assert!(v.windows(2).all(|w| w[0].0 < w[1].0), "{style:?}");
        }
    }

    #[test]
    fn translucency_reaches_real_windows_only_with_a_compositor() {
        assert_eq!(translucency(1.0, true), "");
        let on = translucency(0.9, true);
        assert!(on.contains("window.mojave.mj-app.background { background-color: alpha(@mj_bg, 0.90); }"));
        assert!(on.contains(
            "window.mojave.mj-app .mj-sidebar,\n.mj-window .mj-sidebar { background-color: alpha(@mj_sidebar, 0.90); }"
        ));
        let off = translucency(0.9, false);
        assert!(!off.contains("mj-app"));
        assert!(off.contains(
            ".mj-window .mj-toolbar,\n.mj-window .mj-statusline { background-color: alpha(@mj_surface, 0.90); }"
        ));
    }
}
