use crate::system::Geometry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRole {
    Dock,
    Overlay,
    Panel,
    Notification,
    App,
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    pub name: &'static str,
    pub role: WindowRole,
}

pub const COMPONENTS: [Component; 9] = [
    Component { name: "mojave-shell", role: WindowRole::Dock },
    Component { name: "mojave-launcher", role: WindowRole::Overlay },
    Component { name: "mojave-control", role: WindowRole::Panel },
    Component { name: "mojave-notify", role: WindowRole::Notification },
    Component { name: "mojave-settings", role: WindowRole::App },
    Component { name: "mojave-files", role: WindowRole::App },
    Component { name: "mojave-monitor", role: WindowRole::App },
    Component { name: "mojave-lock", role: WindowRole::Cover },
    Component { name: "mojave-greet", role: WindowRole::Cover },
];

pub const PANEL_GAP: u32 = 6;

pub fn component(name: &str) -> Option<Component> {
    COMPONENTS.into_iter().find(|c| c.name == name)
}

impl WindowRole {
    pub fn of_class(class: &str) -> Option<WindowRole> {
        component(class).map(|c| c.role)
    }

    pub fn window_type(self) -> Option<&'static str> {
        match self {
            WindowRole::Dock => Some("_NET_WM_WINDOW_TYPE_DOCK"),
            WindowRole::Overlay | WindowRole::Panel => Some("_NET_WM_WINDOW_TYPE_DIALOG"),
            WindowRole::Notification => Some("_NET_WM_WINDOW_TYPE_NOTIFICATION"),
            WindowRole::App | WindowRole::Cover => None,
        }
    }

    pub fn bspwm_rule(self) -> Option<&'static str> {
        match self {
            WindowRole::Dock => Some("manage=off"),
            WindowRole::Overlay => Some("state=floating center=on layer=above border=off"),
            WindowRole::Panel => Some("state=floating center=off layer=above border=off"),
            WindowRole::Notification => Some("manage=off focus=off"),
            WindowRole::App | WindowRole::Cover => None,
        }
    }

    pub fn managed(self) -> bool {
        matches!(self, WindowRole::App | WindowRole::Overlay | WindowRole::Panel)
    }

    pub fn listed(self) -> bool {
        self == WindowRole::App
    }

    pub fn override_redirect(self) -> bool {
        self == WindowRole::Cover
    }
}

pub fn top_strut(bar: Geometry, monitors: &[Geometry]) -> Option<[u32; 12]> {
    if bar.width == 0 || bar.height == 0 || bar.y < 0 || bar.x < 0 {
        return None;
    }
    let shadowed = monitors.iter().any(|m| m.y < bar.y && m.overlaps_horizontally(&bar));
    if shadowed {
        return None;
    }
    let top = u32::try_from(bar.bottom()).ok()?;
    let start = bar.x as u32;
    let end = start + bar.width - 1;
    Some([0, 0, top, 0, 0, 0, 0, 0, start, end, 0, 0])
}

pub fn under_bar(monitor: Geometry, size: (u32, u32), below: u32, margin: u32) -> (i32, i32) {
    let width = size.0.min(monitor.width);
    let x = monitor.right() - i64::from(width) - i64::from(margin.min(monitor.width - width));
    let y = i64::from(monitor.y) + i64::from(below.min(monitor.height.saturating_sub(size.1.min(monitor.height))));
    (x as i32, y as i32)
}

pub fn centred(monitor: Geometry, size: (u32, u32)) -> (i32, i32) {
    let off = |space: u32, len: u32| i64::from(space.saturating_sub(len) / 2);
    (
        (i64::from(monitor.x) + off(monitor.width, size.0)) as i32,
        (i64::from(monitor.y) + off(monitor.height, size.1)) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(x: i32, y: i32, width: u32, height: u32) -> Geometry {
        Geometry { x, y, width, height }
    }

    #[test]
    fn every_component_has_one_entry_and_overlays_stay_out_of_the_window_list() {
        for c in COMPONENTS {
            assert_eq!(COMPONENTS.iter().filter(|o| o.name == c.name).count(), 1, "{}", c.name);
        }
        assert_eq!(WindowRole::of_class("mojave-shell"), Some(WindowRole::Dock));
        assert_eq!(WindowRole::of_class("XTerm"), None);
        assert!(WindowRole::of_class("mojave-settings").unwrap().listed());
        assert!(!WindowRole::of_class("mojave-launcher").unwrap().listed());
        assert!(!WindowRole::Dock.managed() && !WindowRole::Notification.managed());
        assert!(WindowRole::Cover.override_redirect() && !WindowRole::Dock.override_redirect());
    }

    #[test]
    fn unmanaged_roles_have_types_bspwm_leaves_alone() {
        assert_eq!(WindowRole::Dock.window_type(), Some("_NET_WM_WINDOW_TYPE_DOCK"));
        assert_eq!(WindowRole::Notification.window_type(), Some("_NET_WM_WINDOW_TYPE_NOTIFICATION"));
        assert!(WindowRole::Panel.bspwm_rule().unwrap().contains("center=off"));
        assert!(WindowRole::App.bspwm_rule().is_none());
    }

    #[test]
    fn strut_spans_the_bar_monitor_only() {
        let left = g(0, 0, 2358, 1280);
        let right = g(2358, 200, 1920, 1080);
        let bar = g(2358, 200, 1920, 26);
        assert_eq!(top_strut(bar, &[left, right]), Some([0, 0, 226, 0, 0, 0, 0, 0, 2358, 4277, 0, 0]));
        assert_eq!(top_strut(g(0, 0, 2358, 26), &[left, right]), Some([0, 0, 26, 0, 0, 0, 0, 0, 0, 2357, 0, 0]));
    }

    #[test]
    fn no_strut_when_a_monitor_sits_above_the_bar() {
        let top = g(0, 0, 1920, 1080);
        let below = g(0, 1080, 1920, 1080);
        assert_eq!(top_strut(g(0, 1080, 1920, 26), &[top, below]), None);
        assert_eq!(top_strut(g(0, 0, 1920, 0), &[top]), None);
    }

    #[test]
    fn panels_hang_under_the_bar_inside_the_monitor() {
        let m = g(1920, 100, 1280, 800);
        assert_eq!(under_bar(m, (360, 500), 32, 8), (2832, 132));
        assert_eq!(under_bar(m, (2000, 900), 32, 8), (1920, 100), "clamped to the monitor");
        assert_eq!(centred(m, (600, 400)), (2260, 300));
        assert_eq!(centred(m, (3000, 400)), (1920, 300));
    }
}
