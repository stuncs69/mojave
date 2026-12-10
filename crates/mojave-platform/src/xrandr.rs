use mojave_core::config::Placement;
use mojave_core::system::{Geometry, OutputInfo, OutputMode, Resolution};

use crate::layout::{Plan, Setting};

pub fn parse_query(text: &str) -> Vec<OutputInfo> {
    let mut outputs: Vec<OutputInfo> = Vec::new();
    for line in text.lines() {
        if line.starts_with(char::is_whitespace) {
            if let (Some(o), Some(mode)) = (outputs.last_mut(), parse_mode(line)) {
                match o.modes.iter_mut().find(|m| m.size == mode.size) {
                    Some(m) => {
                        m.current |= mode.current;
                        m.preferred |= mode.preferred;
                    }
                    None => o.modes.push(mode),
                }
            }
        } else if let Some(o) = parse_output(line) {
            outputs.push(o);
        }
    }
    outputs
}

fn parse_output(line: &str) -> Option<OutputInfo> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let connected = match words.next()? {
        "connected" => true,
        "disconnected" | "unknown" => false,
        _ => return None,
    };
    let mut o = OutputInfo { name: name.into(), connected, primary: false, geometry: None, modes: Vec::new() };
    for word in words.take_while(|w| !w.starts_with('(')) {
        if word == "primary" {
            o.primary = true;
        } else if let Some(g) = parse_geometry(word) {
            o.geometry = Some(g);
        }
    }
    Some(o)
}

fn parse_geometry(word: &str) -> Option<Geometry> {
    let mut parts = word.split('+');
    let size: Resolution = parts.next()?.parse().ok()?;
    let (x, y) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some(Geometry { x, y, width: size.width, height: size.height })
}

fn parse_mode(line: &str) -> Option<OutputMode> {
    let (name, rates) = line.trim().split_once(char::is_whitespace)?;
    let (w, h) = name.split_once('x')?;
    let digits = |s: &str| s[..s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())].parse().ok();
    let size = Resolution { width: w.parse().ok()?, height: digits(h)? };
    if !rates.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(OutputMode { size, current: rates.contains('*'), preferred: rates.contains('+') })
}

pub fn args(plans: &[Plan]) -> Vec<String> {
    let mut args = Vec::new();
    for plan in plans {
        args.extend(["--output".into(), plan.name.clone()]);
        let mode = |args: &mut Vec<String>, mode: &Option<Resolution>| match mode {
            Some(m) => args.extend(["--mode".into(), m.to_string()]),
            None => args.push("--auto".into()),
        };
        match &plan.setting {
            Setting::Off => args.push("--off".into()),
            Setting::Primary { mode: m } => {
                mode(&mut args, m);
                args.extend(["--primary", "--pos", "0x0"].map(String::from));
            }
            Setting::Placed { mode: m, placement, anchor } => {
                mode(&mut args, m);
                let relation = match placement {
                    Placement::Right => "--right-of",
                    Placement::Left => "--left-of",
                    Placement::Above => "--above",
                    Placement::Below => "--below",
                    Placement::Mirror => "--same-as",
                };
                args.extend([relation.into(), anchor.clone()]);
            }
        }
    }
    args
}

#[cfg(target_os = "freebsd")]
mod cli {
    use std::time::Duration;

    use mojave_core::config::Displays;
    use mojave_core::system::OutputInfo;

    use crate::{PlatformError, Result, cmd, layout};

    const TIMEOUT: Duration = Duration::from_secs(15);

    pub fn outputs(probe: bool) -> Result<Vec<OutputInfo>> {
        let flag = if probe { "--query" } else { "--current" };
        Ok(super::parse_query(&cmd::output_within("xrandr", &[flag], TIMEOUT)?))
    }

    pub fn apply(config: &Displays) -> Result<()> {
        let plans = layout::plan(&outputs(true)?, config).map_err(PlatformError::Command)?;
        let args = super::args(&plans);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        cmd::output_within("xrandr", &args, TIMEOUT).map(drop)
    }
}

#[cfg(target_os = "freebsd")]
pub use cli::{apply, outputs};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;

    const QUERY: &str = "\
Screen 0: minimum 320 x 200, current 3840 x 1080, maximum 16384 x 16384
eDP-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 344mm x 194mm
   1920x1080     60.01*+  59.97    59.96    59.93    48.00  
   1680x1050     59.95    59.88  
   1280x1024     60.02  
   1366x768_60.00  59.79  
   1280x720      60.00    59.99    59.86    59.74  
DP-1 disconnected (normal left inverted right x axis y axis)
HDMI-1 connected 1920x1080+1920+0 (normal left inverted right x axis y axis) 597mm x 336mm
   2560x1440     59.95 +
   1920x1080     60.00*   50.00    59.94  
   1920x1080i    60.00    50.00    59.94  
   1280x720      60.00    50.00    59.94  
DP-2 connected (normal left inverted right x axis y axis)
   1920x1200     59.95 +
   1600x1200     60.00  
VGA-1 disconnected 1024x768+3840+0 (normal left inverted right x axis y axis) 0mm x 0mm
DP-3 unknown connection (normal left inverted right x axis y axis)
";

    fn res(width: u32, height: u32) -> Resolution {
        Resolution { width, height }
    }

    #[test]
    fn parses_outputs_modes_and_markers() {
        let outputs = parse_query(QUERY);
        let names: Vec<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["eDP-1", "DP-1", "HDMI-1", "DP-2", "VGA-1", "DP-3"]);

        let edp = &outputs[0];
        assert!(edp.connected && edp.primary);
        assert_eq!(edp.geometry, Some(Geometry { x: 0, y: 0, width: 1920, height: 1080 }));
        assert_eq!(edp.modes.len(), 5);
        assert_eq!(edp.current(), Some(res(1920, 1080)));
        assert_eq!(edp.preferred(), Some(res(1920, 1080)));
        assert!(edp.has_mode(res(1366, 768)));

        let hdmi = &outputs[2];
        assert!(hdmi.connected && !hdmi.primary);
        assert_eq!(hdmi.geometry.map(|g| (g.x, g.width)), Some((1920, 1920)));
        assert_eq!(hdmi.preferred(), Some(res(2560, 1440)));
        assert_eq!(hdmi.current(), Some(res(1920, 1080)));
        let sizes: Vec<String> = hdmi.modes.iter().map(|m| m.size.to_string()).collect();
        assert_eq!(sizes, ["2560x1440", "1920x1080", "1280x720"]);

        let dp2 = &outputs[3];
        assert!(dp2.connected && !dp2.enabled());
        assert_eq!(dp2.current(), None);
        assert_eq!(dp2.preferred(), Some(res(1920, 1200)));

        assert!(!outputs[1].connected && outputs[1].modes.is_empty());
        let vga = &outputs[4];
        assert!(!vga.connected && vga.enabled());
        assert!(!outputs[5].connected);
    }

    #[test]
    fn builds_one_xrandr_call_from_the_layout() {
        let outputs = parse_query(QUERY);
        let mut config = mojave_core::config::Displays::default();
        config.outputs.insert(
            "HDMI-1".into(),
            mojave_core::config::OutputConfig { mode: Some(res(2560, 1440)), primary: true, ..Default::default() },
        );
        config.outputs.insert(
            "eDP-1".into(),
            mojave_core::config::OutputConfig { placement: Placement::Below, ..Default::default() },
        );
        config.outputs.insert(
            "DP-2".into(),
            mojave_core::config::OutputConfig { placement: Placement::Mirror, ..Default::default() },
        );
        let args = args(&layout::plan(&outputs, &config).unwrap());
        assert_eq!(
            args.join(" "),
            "--output eDP-1 --auto --below HDMI-1 \
             --output HDMI-1 --mode 2560x1440 --primary --pos 0x0 \
             --output DP-2 --auto --same-as HDMI-1 \
             --output VGA-1 --off"
        );
    }
}
