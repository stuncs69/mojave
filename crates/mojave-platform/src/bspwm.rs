use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use mojave_core::system::{Geometry, WindowInfo, WorkspaceInfo};
use mojave_core::window::WindowRole;
use serde::Deserialize;

use crate::cmd;
use crate::{PlatformError, Result, WindowManager, WmEvent};

const SUBSCRIPTIONS: [&str; 8] =
    ["report", "node_add", "node_remove", "node_swap", "node_transfer", "node_focus", "node_flag", "desktop_focus"];

const SETTLE_STEP: Duration = Duration::from_millis(100);
const SETTLE_STEPS: u32 = 20;

#[derive(Debug, Clone)]
pub struct Bspwm {
    program: String,
}

impl Default for Bspwm {
    fn default() -> Self {
        Bspwm { program: "bspc".into() }
    }
}

impl Bspwm {
    pub fn new() -> Self {
        Self::default()
    }

    fn monitors(&self) -> Result<Vec<String>> {
        Ok(cmd::output(&self.program, &["query", "-M", "--names"])?.lines().map(str::to_owned).collect())
    }

    fn settled_monitors(&self, done: impl Fn(&[String]) -> bool) -> Result<Vec<String>> {
        let mut current = self.monitors()?;
        for _ in 0..SETTLE_STEPS {
            if done(&current) {
                break;
            }
            thread::sleep(SETTLE_STEP);
            current = self.monitors()?;
        }
        Ok(current)
    }
}

impl WindowManager for Bspwm {
    fn workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        let report = cmd::output(&self.program, &["wm", "-g"])?;
        Ok(parse_report(report.trim()))
    }

    fn focus_workspace(&self, index: u32) -> Result<()> {
        let selector = format!("^{}", u64::from(index) + 1);
        cmd::run(&self.program, &["desktop", "-f", &selector])
    }

    fn watch(&self, on_change: &mut dyn FnMut(WmEvent)) -> Result<()> {
        let mut child = Command::new(&self.program)
            .arg("subscribe")
            .args(SUBSCRIPTIONS)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().ok_or_else(|| PlatformError::Command("bspc subscribe: no stdout".into()))?;
        let mut last = None;
        for line in BufReader::new(stdout).lines() {
            let line = match line {
                Ok(line) => line,
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e.into());
                }
            };
            let line = line.trim();
            if !line.starts_with('W') {
                on_change(WmEvent::Windows);
                continue;
            }
            let workspaces = parse_report(line);
            if last.as_ref() != Some(&workspaces) {
                last = Some(workspaces.clone());
                on_change(WmEvent::Workspaces(workspaces));
            }
        }
        let status = child.wait()?;
        if status.success() { Ok(()) } else { Err(PlatformError::Command(format!("bspc subscribe ended: {status}"))) }
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        let dump = cmd::output(&self.program, &["wm", "-d"])?;
        let mut windows = parse_state(&dump).map_err(|e| PlatformError::Command(format!("bspc wm -d: {e}")))?;
        #[cfg(target_os = "freebsd")]
        {
            let ids: Vec<u64> = windows.iter().map(|w| w.id).collect();
            for (w, title) in windows.iter_mut().zip(crate::xtitle::titles(&ids)) {
                w.title = title.unwrap_or_default();
            }
        }
        for w in windows.iter_mut().filter(|w| w.title.is_empty()) {
            w.title.clone_from(&w.class);
        }
        Ok(windows)
    }

    fn focus_window(&self, id: u64) -> Result<()> {
        cmd::run(&self.program, &["node", &format!("{id:#x}"), "-f"])
    }

    fn reserve_top(&self, monitor: Geometry, height: u32) -> Result<()> {
        let state = || {
            let dump = cmd::output(&self.program, &["wm", "-d"])?;
            parse_monitors(&dump).map_err(|e| PlatformError::Command(format!("bspc wm -d: {e}")))
        };
        let mut current = state()?;
        for _ in 0..SETTLE_STEPS {
            if monitor_at(&current, monitor).is_some() {
                break;
            }
            thread::sleep(SETTLE_STEP);
            current = state()?;
        }
        let Some(target) = monitor_at(&current, monitor).map(|m| m.id) else {
            let Geometry { x, y, width, height } = monitor;
            return Err(PlatformError::Command(format!("bspwm has no monitor at {width}x{height}+{x}+{y}")));
        };
        for m in &current {
            let padding = if m.id == target { height } else { 0 };
            if m.top_padding != padding as i32 {
                cmd::run(
                    &self.program,
                    &["config", "-m", &format!("{:#x}", m.id), "top_padding", &padding.to_string()],
                )?;
            }
        }
        Ok(())
    }

    fn set_border_colors(&self, normal: &str, focused: &str) -> Result<()> {
        cmd::run(&self.program, &["config", "normal_border_color", normal])?;
        cmd::run(&self.program, &["config", "focused_border_color", focused])
    }

    fn arrange_monitors(&self, monitors: &[String], workspaces: u32) -> Result<()> {
        let current = self.settled_monitors(|c| c.len() == monitors.len() && monitors.iter().all(|m| c.contains(m)))?;
        for args in monitor_commands(monitors, &current, workspaces) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            cmd::run(&self.program, &args)?;
        }
        Ok(())
    }
}

pub fn monitor_commands(wanted: &[String], current: &[String], workspaces: u32) -> Vec<Vec<String>> {
    let order: Vec<&String> =
        wanted.iter().filter(|m| current.contains(m)).chain(current.iter().filter(|m| !wanted.contains(m))).collect();
    let Some((primary, rest)) = order.split_first() else { return Vec::new() };
    let workspaces = workspaces.max(1);
    let mut cmds = Vec::with_capacity(order.len() + 1);
    if !rest.is_empty() {
        cmds.push(["wm", "-O"].into_iter().map(String::from).chain(order.iter().map(|m| (*m).clone())).collect());
    }
    let mut first: Vec<String> = vec!["monitor".into(), (*primary).clone(), "-d".into()];
    first.extend((1..=workspaces).map(|n| n.to_string()));
    cmds.push(first);
    for (n, m) in (workspaces + 1..).zip(rest) {
        cmds.push(vec!["monitor".into(), (*m).clone(), "-d".into(), n.to_string()]);
    }
    cmds
}

pub fn parse_report(line: &str) -> Vec<WorkspaceInfo> {
    let Some(body) = line.strip_prefix('W') else { return Vec::new() };

    let mut monitors: Vec<(bool, Vec<WorkspaceInfo>)> = Vec::new();
    let mut global = 0u32;
    for item in body.split(':') {
        let mut chars = item.chars();
        let Some(code) = chars.next() else { continue };
        let name = chars.as_str();
        match code {
            'M' | 'm' => monitors.push((code == 'M', Vec::new())),
            'O' | 'o' | 'F' | 'f' | 'U' | 'u' => {
                let Some((_, desktops)) = monitors.last_mut() else { continue };
                desktops.push(WorkspaceInfo {
                    index: global,
                    name: name.to_owned(),
                    occupied: matches!(code, 'O' | 'o' | 'U' | 'u'),
                    focused: code.is_ascii_uppercase(),
                    urgent: matches!(code, 'U' | 'u'),
                });
                global += 1;
            }
            _ => {}
        }
    }
    let focused = monitors.iter().position(|(focused, _)| *focused).unwrap_or(0);
    if focused < monitors.len() { monitors.swap_remove(focused).1 } else { Vec::new() }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BspMonitor {
    pub id: u32,
    pub name: String,
    pub rectangle: Option<Geometry>,
    pub top_padding: i32,
}

pub fn monitor_at(monitors: &[BspMonitor], want: Geometry) -> Option<&BspMonitor> {
    monitors
        .iter()
        .find(|m| m.rectangle == Some(want))
        .or_else(|| monitors.iter().find(|m| m.rectangle.is_some_and(|r| r.contains(want.x, want.y))))
}

pub fn parse_monitors(json: &str) -> Result<Vec<BspMonitor>, serde_json::Error> {
    let state: State = serde_json::from_str(json)?;
    Ok(state
        .monitors
        .into_iter()
        .map(|m| BspMonitor { id: m.id, name: m.name, rectangle: m.rectangle, top_padding: m.padding.top })
        .collect())
}

pub fn managed_clients(json: &str) -> Result<Vec<(u64, String)>, serde_json::Error> {
    let state: State = serde_json::from_str(json)?;
    let mut out = Vec::new();
    for desktop in state.monitors.iter().flat_map(|m| &m.desktops) {
        let mut stack: Vec<&Node> = desktop.root.as_deref().into_iter().collect();
        while let Some(node) = stack.pop() {
            if let Some(client) = &node.client {
                out.push((u64::from(node.id), client.class_name.clone()));
            }
            stack.extend(node.second_child.as_deref());
            stack.extend(node.first_child.as_deref());
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    focused_monitor_id: u32,
    monitors: Vec<Monitor>,
    #[serde(default)]
    focus_history: Vec<HistoryEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    id: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    rectangle: Option<Geometry>,
    #[serde(default)]
    padding: Padding,
    focused_desktop_id: u32,
    desktops: Vec<Desktop>,
}

#[derive(Deserialize, Default)]
struct Padding {
    top: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Desktop {
    id: u32,
    focused_node_id: u32,
    root: Option<Box<Node>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: u32,
    #[serde(default)]
    hidden: bool,
    first_child: Option<Box<Node>>,
    second_child: Option<Box<Node>>,
    client: Option<Client>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    class_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryEntry {
    node_id: u32,
}

pub fn parse_state(json: &str) -> Result<Vec<WindowInfo>, serde_json::Error> {
    let state: State = serde_json::from_str(json)?;
    let mut recency: HashMap<u32, u32> = HashMap::new();
    for entry in state.focus_history.iter().rev().filter(|e| e.node_id != 0) {
        let next = recency.len() as u32;
        recency.entry(entry.node_id).or_insert(next);
    }
    let never = recency.len() as u32;
    let focused = state
        .monitors
        .iter()
        .find(|m| m.id == state.focused_monitor_id)
        .and_then(|m| m.desktops.iter().find(|d| d.id == m.focused_desktop_id))
        .map(|d| d.focused_node_id);

    let mut windows = Vec::new();
    let desktops = state.monitors.iter().flat_map(|m| &m.desktops);
    for (index, desktop) in (0u32..).zip(desktops) {
        let mut stack: Vec<&Node> = desktop.root.as_deref().into_iter().collect();
        while let Some(node) = stack.pop() {
            if node.hidden {
                continue;
            }
            if let Some(client) = &node.client
                && WindowRole::of_class(&client.class_name).is_none_or(WindowRole::listed)
            {
                windows.push(WindowInfo {
                    id: node.id.into(),
                    desktop: index,
                    title: String::new(),
                    class: client.class_name.clone(),
                    focused: focused == Some(node.id),
                    recency: recency.get(&node.id).copied().unwrap_or(never),
                });
            }
            stack.extend(node.second_child.as_deref());
            stack.extend(node.first_child.as_deref());
        }
    }
    Ok(windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(index: u32, name: &str, occupied: bool, focused: bool, urgent: bool) -> WorkspaceInfo {
        WorkspaceInfo { index, name: name.into(), occupied, focused, urgent }
    }

    #[test]
    fn single_monitor() {
        let got = parse_report("WMeDP-1:O1:o2:f3:f4:f5:LT:TT:G");
        assert_eq!(
            got,
            vec![
                ws(0, "1", true, true, false),
                ws(1, "2", true, false, false),
                ws(2, "3", false, false, false),
                ws(3, "4", false, false, false),
                ws(4, "5", false, false, false),
            ]
        );
    }

    #[test]
    fn free_focused_and_urgent_desktops() {
        let got = parse_report("WMLVDS1:o1:F2:u3:LM:TF:G");
        assert_eq!(got[1], ws(1, "2", false, true, false));
        assert_eq!(got[2], ws(2, "3", true, false, true));
        let got = parse_report("WMLVDS1:U1:f2:LT");
        assert_eq!(got[0], ws(0, "1", true, true, true));
    }

    #[test]
    fn multi_monitor_uses_focused_monitor_with_global_indices() {
        let line = "WmeDP-1:O1:o2:f3:LT:TT:G:MHDMI-1:o4:U5:f6:LM:TF:GS";
        let got = parse_report(line);
        assert_eq!(
            got,
            vec![ws(3, "4", true, false, false), ws(4, "5", true, true, true), ws(5, "6", false, false, false)]
        );

        let got = parse_report("WMeDP-1:o1:F2:mHDMI-1:O3:f4");
        assert_eq!(got, vec![ws(0, "1", true, false, false), ws(1, "2", false, true, false)]);
    }

    #[test]
    fn names_and_garbage() {
        let got = parse_report("WMeDP-1:Oweb:fcode:fI:LT");
        let names: Vec<_> = got.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["web", "code", "I"]);
        assert!(parse_report("").is_empty());
        assert!(parse_report("not a report").is_empty());
        assert!(parse_report("WO1:o2").is_empty(), "desktops before any monitor are dropped");

        assert_eq!(parse_report("Wma:o1:mb:f2").len(), 1);
    }

    #[test]
    fn primary_monitor_comes_first_with_the_workspaces() {
        let names = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
        let cmds = monitor_commands(&names(&["HDMI-1", "eDP-1"]), &names(&["eDP-1", "HDMI-1", "DP-2"]), 3);
        let lines: Vec<String> = cmds.iter().map(|c| c.join(" ")).collect();
        assert_eq!(
            lines,
            ["wm -O HDMI-1 eDP-1 DP-2", "monitor HDMI-1 -d 1 2 3", "monitor eDP-1 -d 4", "monitor DP-2 -d 5"]
        );
        let cmds = monitor_commands(&names(&["eDP-1", "HDMI-1"]), &names(&["eDP-1"]), 5);
        assert_eq!(cmds, [names(&["monitor", "eDP-1", "-d", "1", "2", "3", "4", "5"])]);
        assert!(monitor_commands(&names(&["eDP-1"]), &[], 5).is_empty());
    }

    const STATE: &str = r#"{"focusedMonitorId":2097153,"primaryMonitorId":2097153,"clientsCount":4,
    "monitors":[
     {"name":"eDP-1","id":2097153,"randrId":66,"wired":true,"stickyCount":0,"windowGap":8,"borderWidth":1,
      "focusedDesktopId":2097154,"padding":{"top":26,"right":0,"bottom":0,"left":0},
      "rectangle":{"x":0,"y":0,"width":1920,"height":1080},
      "desktops":[
       {"name":"1","id":2097154,"layout":"tiled","userLayout":"tiled","windowGap":8,"borderWidth":1,
        "focusedNodeId":23068675,"padding":{"top":0,"right":0,"bottom":0,"left":0},
        "root":{"id":6291462,"splitType":"vertical","splitRatio":0.52,"vacant":false,"hidden":false,
         "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
         "rectangle":{"x":0,"y":26,"width":1920,"height":1054},"constraints":{"min_width":32,"min_height":32},
         "firstChild":{"id":20971523,"splitType":"vertical","splitRatio":0.52,"vacant":false,"hidden":false,
          "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
          "rectangle":{"x":0,"y":26,"width":998,"height":1054},"constraints":{"min_width":32,"min_height":32},
          "firstChild":null,"secondChild":null,
          "client":{"className":"XTerm","instanceName":"xterm","borderWidth":1,"state":"tiled",
           "lastState":"tiled","layer":"normal","lastLayer":"normal","urgent":false,"shown":true,
           "tiledRectangle":{"x":0,"y":26,"width":998,"height":1054},
           "floatingRectangle":{"x":0,"y":0,"width":484,"height":316}}},
         "secondChild":{"id":6291463,"splitType":"horizontal","splitRatio":0.5,"vacant":false,"hidden":false,
          "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
          "rectangle":{"x":1006,"y":26,"width":914,"height":1054},"constraints":{"min_width":32,"min_height":32},
          "firstChild":{"id":23068675,"splitType":"vertical","splitRatio":0.52,"vacant":false,"hidden":false,
           "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
           "rectangle":{"x":1006,"y":26,"width":914,"height":523},"constraints":{"min_width":32,"min_height":32},
           "firstChild":null,"secondChild":null,
           "client":{"className":"firefox","instanceName":"Navigator","borderWidth":1,"state":"tiled",
            "lastState":"tiled","layer":"normal","lastLayer":"normal","urgent":false,"shown":true,
            "tiledRectangle":{"x":1006,"y":26,"width":914,"height":523},
            "floatingRectangle":{"x":0,"y":0,"width":800,"height":600}}},
          "secondChild":{"id":25165831,"splitType":"vertical","splitRatio":0.52,"vacant":true,"hidden":true,
           "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
           "rectangle":{"x":1006,"y":557,"width":914,"height":523},"constraints":{"min_width":32,"min_height":32},
           "firstChild":null,"secondChild":null,
           "client":{"className":"mpv","instanceName":"gl","borderWidth":1,"state":"tiled",
            "lastState":"tiled","layer":"normal","lastLayer":"normal","urgent":false,"shown":false,
            "tiledRectangle":{"x":1006,"y":557,"width":914,"height":523},
            "floatingRectangle":{"x":0,"y":0,"width":640,"height":360}}},
          "client":null},
         "client":null}},
       {"name":"2","id":2097155,"layout":"monocle","userLayout":"monocle","windowGap":8,"borderWidth":1,
        "focusedNodeId":0,"padding":{"top":0,"right":0,"bottom":0,"left":0},"root":null}]},
     {"name":"HDMI-1","id":2097160,"randrId":70,"wired":true,"stickyCount":0,"windowGap":8,"borderWidth":1,
      "focusedDesktopId":2097161,"padding":{"top":0,"right":0,"bottom":0,"left":0},
      "rectangle":{"x":1920,"y":0,"width":2560,"height":1440},
      "desktops":[
       {"name":"3","id":2097161,"layout":"tiled","userLayout":"tiled","windowGap":8,"borderWidth":1,
        "focusedNodeId":27262979,"padding":{"top":0,"right":0,"bottom":0,"left":0},
        "root":{"id":27262979,"splitType":"vertical","splitRatio":0.52,"vacant":false,"hidden":false,
         "sticky":false,"private":false,"locked":false,"marked":false,"presel":null,
         "rectangle":{"x":1920,"y":0,"width":2560,"height":1440},"constraints":{"min_width":32,"min_height":32},
         "firstChild":null,"secondChild":null,
         "client":{"className":"Gimp","instanceName":"gimp","borderWidth":1,"state":"tiled",
          "lastState":"tiled","layer":"normal","lastLayer":"normal","urgent":false,"shown":true,
          "tiledRectangle":{"x":1920,"y":0,"width":2560,"height":1440},
          "floatingRectangle":{"x":0,"y":0,"width":800,"height":600}}}}]}],
    "focusHistory":[{"monitorId":2097153,"desktopId":2097154,"nodeId":20971523},
     {"monitorId":2097160,"desktopId":2097161,"nodeId":27262979},
     {"monitorId":2097153,"desktopId":2097155,"nodeId":0},
     {"monitorId":2097153,"desktopId":2097154,"nodeId":23068675}],
    "stackingList":[20971523,25165831,23068675,27262979]}"#;

    #[test]
    fn state_lists_visible_windows_in_tiling_order() {
        let got = parse_state(STATE).unwrap();
        let summary: Vec<(u64, u32, &str, bool, u32)> =
            got.iter().map(|w| (w.id, w.desktop, w.class.as_str(), w.focused, w.recency)).collect();
        assert_eq!(
            summary,
            [(20971523, 0, "XTerm", false, 2), (23068675, 0, "firefox", true, 0), (27262979, 2, "Gimp", false, 1),]
        );
        assert!(got.iter().all(|w| w.title.is_empty()));
    }

    #[test]
    fn state_without_windows_or_history() {
        let json = r#"{"focusedMonitorId":1,"clientsCount":0,"monitors":[{"name":"eDP-1","id":1,
            "focusedDesktopId":2,"desktops":[{"name":"1","id":2,"focusedNodeId":0,"root":null}]}],
            "focusHistory":[],"stackingList":[]}"#;
        assert!(parse_state(json).unwrap().is_empty());
        assert!(parse_state("not json").is_err());
    }

    #[test]
    fn monitors_carry_rectangles_and_padding() {
        let got = parse_monitors(STATE).unwrap();
        let summary: Vec<(&str, Option<Geometry>, i32)> =
            got.iter().map(|m| (m.name.as_str(), m.rectangle, m.top_padding)).collect();
        assert_eq!(
            summary,
            [
                ("eDP-1", Some(Geometry { x: 0, y: 0, width: 1920, height: 1080 }), 26),
                ("HDMI-1", Some(Geometry { x: 1920, y: 0, width: 2560, height: 1440 }), 0),
            ]
        );
        let classes: Vec<String> = managed_clients(STATE).unwrap().into_iter().map(|(_, c)| c).collect();
        assert_eq!(classes, ["XTerm", "firefox", "mpv", "Gimp"]);
    }

    #[test]
    fn bar_monitor_is_found_by_geometry_whatever_its_name() {
        let m = |id, x, y, width, height| BspMonitor {
            id,
            name: if id == 1 { "default".into() } else { "MONITOR".into() },
            rectangle: Some(Geometry { x, y, width, height }),
            top_padding: 0,
        };
        let monitors = [m(1, 0, 0, 2358, 1280), m(2, 2358, 300, 1920, 1080)];
        let at = |x, y, width, height| monitor_at(&monitors, Geometry { x, y, width, height }).map(|m| m.id);
        assert_eq!(at(0, 0, 2358, 1280), Some(1));
        assert_eq!(at(2358, 300, 1920, 1080), Some(2));
        assert_eq!(at(2358, 300, 1280, 720), Some(2), "a stale size still finds the monitor by its origin");
        assert_eq!(at(5000, 0, 800, 600), None);
        let unknown = BspMonitor { rectangle: None, ..m(3, 0, 0, 1, 1) };
        assert_eq!(monitor_at(&[unknown], Geometry { x: 0, y: 0, width: 1, height: 1 }), None);
    }

    #[test]
    fn mojave_overlays_stay_out_of_the_window_list() {
        let json = STATE
            .replace(r#""className":"firefox""#, r#""className":"mojave-launcher""#)
            .replace(r#""className":"Gimp""#, r#""className":"mojave-settings""#);
        let classes: Vec<String> = parse_state(&json).unwrap().into_iter().map(|w| w.class).collect();
        assert_eq!(classes, ["XTerm", "mojave-settings"]);
    }

    #[test]
    #[ignore]
    fn reserves_room_on_a_live_bspwm() {
        let state = || parse_monitors(&cmd::output("bspc", &["wm", "-d"]).unwrap()).unwrap();
        let monitor = state()[0].rectangle.expect("bspwm reports monitor rectangles");
        let wm = Bspwm::new();
        wm.reserve_top(monitor, 31).unwrap();
        assert_eq!(state()[0].top_padding, 31);
        wm.reserve_top(monitor, 26).unwrap();
        assert_eq!(state()[0].top_padding, 26);
    }
}
