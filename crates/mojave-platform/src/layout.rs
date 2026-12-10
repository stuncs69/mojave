use mojave_core::config::{Displays, Placement};
use mojave_core::system::{Geometry, OutputInfo, Resolution};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    Off,
    Primary { mode: Option<Resolution> },
    Placed { mode: Option<Resolution>, placement: Placement, anchor: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub name: String,
    pub setting: Setting,
}

pub fn primary<'a>(outputs: &'a [OutputInfo], config: &Displays) -> Option<&'a OutputInfo> {
    let on = || outputs.iter().filter(|o| o.connected && config.output(&o.name).enabled);
    on().find(|o| config.output(&o.name).primary).or_else(|| on().find(|o| o.primary)).or_else(|| on().next())
}

pub fn plan(outputs: &[OutputInfo], config: &Displays) -> Result<Vec<Plan>, String> {
    if !outputs.iter().any(|o| o.connected) {
        return Err("no display is connected".into());
    }
    let Some(primary) = primary(outputs, config) else {
        return Err("refusing to switch off every display".into());
    };
    let mode = |o: &OutputInfo| config.output(&o.name).mode.filter(|m| o.has_mode(*m));
    let primary_mode = mode(primary).or_else(|| primary.preferred());
    let mut chain: [&str; 4] = [&primary.name; 4];
    let mut plans = Vec::with_capacity(outputs.len());
    for o in outputs {
        let c = config.output(&o.name);
        let setting = if o.name == primary.name {
            Setting::Primary { mode: mode(o) }
        } else if !o.connected && !o.enabled() {
            continue;
        } else if !o.connected || !c.enabled {
            Setting::Off
        } else {
            let side = match c.placement {
                Placement::Right => 0,
                Placement::Left => 1,
                Placement::Above => 2,
                Placement::Below => 3,
                Placement::Mirror => {
                    let mode = mode(o).or(primary_mode.filter(|m| o.has_mode(*m)));
                    let anchor = primary.name.clone();
                    plans.push(Plan {
                        name: o.name.clone(),
                        setting: Setting::Placed { mode, placement: c.placement, anchor },
                    });
                    continue;
                }
            };
            let anchor = std::mem::replace(&mut chain[side], &o.name).to_owned();
            Setting::Placed { mode: mode(o), placement: c.placement, anchor }
        };
        plans.push(Plan { name: o.name.clone(), setting });
    }
    Ok(plans)
}

pub fn monitors(outputs: &[OutputInfo]) -> Vec<String> {
    let mut on: Vec<&OutputInfo> = outputs.iter().filter(|o| o.enabled()).collect();
    on.sort_by_key(|o| !o.primary);
    let mut seen: Vec<Geometry> = Vec::with_capacity(on.len());
    on.into_iter()
        .filter(|o| {
            let g = o.geometry.expect("enabled");
            let new = !seen.contains(&g);
            seen.push(g);
            new
        })
        .map(|o| o.name.clone())
        .collect()
}

pub fn simulate(outputs: &mut [OutputInfo], plans: &[Plan]) {
    let mut ordered: Vec<&Plan> = plans.iter().collect();
    ordered.sort_by_key(|p| !matches!(p.setting, Setting::Primary { .. }));
    for plan in ordered {
        let Some(i) = outputs.iter().position(|o| o.name == plan.name) else { continue };
        let (mode, at) = match &plan.setting {
            Setting::Off => (None, None),
            Setting::Primary { mode } => (*mode, Some((Placement::Right, None))),
            Setting::Placed { mode, placement, anchor } => {
                let anchor = outputs.iter().find(|o| o.name == *anchor).and_then(|o| o.geometry);
                (*mode, Some((*placement, anchor)))
            }
        };
        let o = &mut outputs[i];
        let size = mode.or_else(|| o.preferred()).filter(|_| at.is_some());
        o.geometry = size.zip(at).map(|(s, (placement, anchor))| {
            let (width, height) = (s.width, s.height);
            let Some(a) = anchor else { return Geometry { x: 0, y: 0, width, height } };
            let (x, y) = match placement {
                Placement::Right => (a.x + a.width as i32, a.y),
                Placement::Left => (a.x - width as i32, a.y),
                Placement::Above => (a.x, a.y - height as i32),
                Placement::Below => (a.x, a.y + a.height as i32),
                Placement::Mirror => (a.x, a.y),
            };
            Geometry { x, y, width, height }
        });
        for m in &mut o.modes {
            m.current = Some(m.size) == size;
        }
        o.primary = matches!(plan.setting, Setting::Primary { .. });
    }
    let on = || outputs.iter().filter_map(|o| o.geometry);
    let (dx, dy) = (on().map(|g| g.x).min().unwrap_or(0), on().map(|g| g.y).min().unwrap_or(0));
    for g in outputs.iter_mut().filter_map(|o| o.geometry.as_mut()) {
        g.x -= dx;
        g.y -= dy;
    }
}

#[cfg(test)]
mod tests {
    use mojave_core::config::OutputConfig;
    use mojave_core::system::OutputMode;

    use super::*;

    fn res(width: u32, height: u32) -> Resolution {
        Resolution { width, height }
    }

    fn output(name: &str, connected: bool, geometry: Option<(i32, i32)>, sizes: &[(u32, u32)]) -> OutputInfo {
        let modes: Vec<OutputMode> = sizes
            .iter()
            .enumerate()
            .map(|(i, &(w, h))| OutputMode {
                size: res(w, h),
                current: i == 0 && geometry.is_some(),
                preferred: i == 0,
            })
            .collect();
        let geometry = geometry.map(|(x, y)| Geometry { x, y, width: sizes[0].0, height: sizes[0].1 });
        OutputInfo { name: name.into(), connected, primary: false, geometry, modes }
    }

    fn config(entries: &[(&str, OutputConfig)]) -> Displays {
        Displays { outputs: entries.iter().map(|(n, c)| ((*n).to_owned(), c.clone())).collect() }
    }

    fn placed(placement: Placement, anchor: &str, mode: Option<Resolution>) -> Setting {
        Setting::Placed { mode, placement, anchor: anchor.into() }
    }

    fn laptop_and_hdmi() -> Vec<OutputInfo> {
        let mut edp = output("eDP-1", true, Some((0, 0)), &[(1920, 1080), (1280, 720)]);
        edp.primary = true;
        vec![
            edp,
            output("DP-1", false, None, &[]),
            output("HDMI-1", true, None, &[(2560, 1440), (1920, 1080), (1280, 720)]),
        ]
    }

    #[test]
    fn unconfigured_outputs_go_auto_right_of_the_primary() {
        let plans = plan(&laptop_and_hdmi(), &Displays::default()).unwrap();
        assert_eq!(
            plans,
            [
                Plan { name: "eDP-1".into(), setting: Setting::Primary { mode: None } },
                Plan { name: "HDMI-1".into(), setting: placed(Placement::Right, "eDP-1", None) },
            ]
        );
    }

    #[test]
    fn configured_primary_wins_and_sides_chain_outward() {
        let mut outputs = laptop_and_hdmi();
        outputs.push(output("DP-2", true, None, &[(1920, 1200)]));
        outputs.push(output("DP-3", true, None, &[(1024, 768)]));
        let hdmi = OutputConfig { primary: true, mode: Some(res(1920, 1080)), ..Default::default() };
        let edp = OutputConfig { placement: Placement::Left, ..Default::default() };
        let dp3 = OutputConfig { placement: Placement::Left, ..Default::default() };
        let plans = plan(&outputs, &config(&[("HDMI-1", hdmi), ("eDP-1", edp), ("DP-3", dp3)])).unwrap();
        let settings: Vec<(&str, &Setting)> = plans.iter().map(|p| (p.name.as_str(), &p.setting)).collect();
        assert_eq!(
            settings,
            [
                ("eDP-1", &placed(Placement::Left, "HDMI-1", None)),
                ("HDMI-1", &Setting::Primary { mode: Some(res(1920, 1080)) }),
                ("DP-2", &placed(Placement::Right, "HDMI-1", None)),
                ("DP-3", &placed(Placement::Left, "eDP-1", None)),
            ]
        );
        simulate(&mut outputs, &plans);
        let at = |n: &str| outputs.iter().find(|o| o.name == n).unwrap().geometry.map(|g| (g.x, g.y, g.width));
        assert_eq!(at("DP-3"), Some((0, 0, 1024)));
        assert_eq!(at("eDP-1"), Some((1024, 0, 1920)));
        assert_eq!(at("HDMI-1"), Some((2944, 0, 1920)));
        assert_eq!(at("DP-2"), Some((4864, 0, 1920)));
        assert!(outputs[2].primary && !outputs[0].primary);
        assert_eq!(monitors(&outputs), ["HDMI-1", "eDP-1", "DP-2", "DP-3"]);
    }

    #[test]
    fn mirror_borrows_the_primary_mode_and_shares_one_monitor() {
        let mut outputs = laptop_and_hdmi();
        let mirror = OutputConfig { placement: Placement::Mirror, ..Default::default() };
        let plans = plan(&outputs, &config(&[("HDMI-1", mirror)])).unwrap();
        assert_eq!(plans[1].setting, placed(Placement::Mirror, "eDP-1", Some(res(1920, 1080))));
        simulate(&mut outputs, &plans);
        assert_eq!(outputs[2].geometry, outputs[0].geometry);
        assert_eq!(outputs[2].current(), Some(res(1920, 1080)));
        assert_eq!(monitors(&outputs), ["eDP-1"]);
    }

    #[test]
    fn unknown_modes_fall_back_to_preferred() {
        let hdmi = OutputConfig { mode: Some(res(800, 600)), ..Default::default() };
        let plans = plan(&laptop_and_hdmi(), &config(&[("HDMI-1", hdmi)])).unwrap();
        assert_eq!(plans[1].setting, placed(Placement::Right, "eDP-1", None));
    }

    #[test]
    fn disabling_the_primary_moves_it_and_unplugged_outputs_switch_off() {
        let mut outputs = laptop_and_hdmi();
        outputs.push(output("VGA-1", false, Some((1920, 0)), &[(1024, 768)]));
        let off = OutputConfig { enabled: false, primary: true, ..Default::default() };
        let plans = plan(&outputs, &config(&[("eDP-1", off)])).unwrap();
        let settings: Vec<(&str, &Setting)> = plans.iter().map(|p| (p.name.as_str(), &p.setting)).collect();
        assert_eq!(
            settings,
            [("eDP-1", &Setting::Off), ("HDMI-1", &Setting::Primary { mode: None }), ("VGA-1", &Setting::Off)]
        );
        simulate(&mut outputs, &plans);
        assert_eq!(outputs[2].geometry, Some(Geometry { x: 0, y: 0, width: 2560, height: 1440 }));
        assert!(outputs[0].geometry.is_none() && outputs[3].geometry.is_none());
    }

    #[test]
    fn refuses_to_switch_everything_off() {
        let off = OutputConfig { enabled: false, ..Default::default() };
        let err = plan(&laptop_and_hdmi(), &config(&[("eDP-1", off.clone()), ("HDMI-1", off)])).unwrap_err();
        assert!(err.contains("every display"));
        assert!(plan(&[output("DP-1", false, None, &[])], &Displays::default()).is_err());
    }
}
