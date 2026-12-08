use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use mojave_core::system::WorkspaceInfo;

use crate::cmd;
use crate::{PlatformError, Result, WindowManager};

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

    fn watch(&self, on_change: &mut dyn FnMut(Vec<WorkspaceInfo>)) -> Result<()> {
        let mut child = Command::new(&self.program)
            .args(["subscribe", "report"])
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
            let workspaces = parse_report(line.trim());

            if last.as_ref() != Some(&workspaces) {
                last = Some(workspaces.clone());
                on_change(workspaces);
            }
        }
        let status = child.wait()?;
        if status.success() { Ok(()) } else { Err(PlatformError::Command(format!("bspc subscribe ended: {status}"))) }
    }

    fn set_border_colors(&self, normal: &str, focused: &str) -> Result<()> {
        cmd::run(&self.program, &["config", "normal_border_color", normal])?;
        cmd::run(&self.program, &["config", "focused_border_color", focused])
    }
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
}
