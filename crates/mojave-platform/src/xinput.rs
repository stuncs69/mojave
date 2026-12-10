use mojave_core::config::Input;
use mojave_core::system::{PointerDevice, PointerFeatures};

const TAPPING: &str = "libinput Tapping Enabled";
const NATURAL_SCROLLING: &str = "libinput Natural Scrolling Enabled";
const ACCEL_SPEED: &str = "libinput Accel Speed";
const DISABLE_WHILE_TYPING: &str = "libinput Disable While Typing Enabled";

pub fn parse_list(text: &str) -> Vec<(u32, String)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.trim_start_matches(['⎡', '⎜', '⎣', '↳', '∼', ' ']).trim_end();
            let id = fields.next()?.strip_prefix("id=")?.parse().ok()?;
            let role = fields.next()?;
            let slave_pointer = role.starts_with("[slave") && role.contains("pointer");
            (slave_pointer && !name.contains("XTEST")).then(|| (id, name.to_owned()))
        })
        .collect()
}

pub fn parse_props(text: &str) -> Vec<&str> {
    text.lines().filter_map(|line| line.split_once("):")?.0.rsplit_once(" (").map(|(name, _)| name.trim())).collect()
}

pub fn device(id: u32, name: &str, props: &[&str]) -> PointerDevice {
    let has = |p: &str| props.contains(&p);
    let features = PointerFeatures {
        tap_to_click: has(TAPPING),
        natural_scrolling: has(NATURAL_SCROLLING),
        pointer_speed: has(ACCEL_SPEED),
        disable_while_typing: has(DISABLE_WHILE_TYPING),
    };
    let lower = name.to_lowercase();
    let touchpad = features.tap_to_click
        || props.iter().any(|p| p.starts_with("Synaptics"))
        || ["touchpad", "trackpad", "glidepoint"].iter().any(|w| lower.contains(w));
    PointerDevice { id, name: name.to_owned(), touchpad, features }
}

pub fn set_props(device: &PointerDevice, config: &Input) -> Vec<[String; 4]> {
    let f = device.features;
    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    let speed = if config.pointer_speed.is_finite() { config.pointer_speed.clamp(-1.0, 1.0) } else { 0.0 };
    [
        (f.tap_to_click, TAPPING, flag(config.tap_to_click)),
        (f.natural_scrolling, NATURAL_SCROLLING, flag(config.natural_scrolling)),
        (f.pointer_speed, ACCEL_SPEED, format!("{speed:.3}")),
        (f.disable_while_typing, DISABLE_WHILE_TYPING, flag(config.disable_while_typing)),
    ]
    .into_iter()
    .filter(|(supported, ..)| *supported)
    .map(|(_, prop, value)| ["set-prop".into(), device.id.to_string(), prop.into(), value])
    .collect()
}

#[cfg(target_os = "freebsd")]
mod cli {
    use mojave_core::config::Input;
    use mojave_core::system::PointerDevice;

    use crate::{PlatformError, Result, cmd};

    pub struct Xinput;

    impl crate::Input for Xinput {
        fn pointers(&self) -> Result<Vec<PointerDevice>> {
            let list = cmd::output("xinput", &["list"])?;
            Ok(super::parse_list(&list)
                .into_iter()
                .filter_map(|(id, name)| {
                    let props = cmd::output("xinput", &["list-props", &id.to_string()]).ok()?;
                    Some(super::device(id, &name, &super::parse_props(&props)))
                })
                .collect())
        }

        fn apply(&self, config: &Input) -> Result<()> {
            let mut errors = Vec::new();
            for device in self.pointers()? {
                for args in super::set_props(&device, config) {
                    if let Err(e) = cmd::run("xinput", &args.each_ref().map(String::as_str)) {
                        errors.push(format!("{}: {e}", device.name));
                    }
                }
            }
            if errors.is_empty() { Ok(()) } else { Err(PlatformError::Command(errors.join("; "))) }
        }
    }
}

#[cfg(target_os = "freebsd")]
pub use cli::Xinput;

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
⎡ Virtual core pointer                    \tid=2\t[master pointer  (3)]
⎜   ↳ Virtual core XTEST pointer              \tid=4\t[slave  pointer  (2)]
⎜   ↳ SynPS/2 Synaptics TouchPad              \tid=11\t[slave  pointer  (2)]
⎜   ↳ TPPS/2 IBM TrackPoint                   \tid=12\t[slave  pointer  (2)]
⎜   ↳ Logitech USB Receiver Mouse             \tid=14\t[slave  pointer  (2)]
⎣ Virtual core keyboard                   \tid=3\t[master keyboard (2)]
    ↳ Virtual core XTEST keyboard             \tid=5\t[slave  keyboard (3)]
    ↳ Power Button                            \tid=6\t[slave  keyboard (3)]
    ↳ AT Translated Set 2 keyboard            \tid=10\t[slave  keyboard (3)]
∼ Wacom Intuos S Pen                          \tid=15\t[floating slave]
";

    const LIBINPUT_TOUCHPAD: &str = "\
Device 'SynPS/2 Synaptics TouchPad':
\tDevice Enabled (147):\t1
\tCoordinate Transformation Matrix (149):\t1.000000, 0.000000, 0.000000, 0.000000, 1.000000, 0.000000, 0.000000, 0.000000, 1.000000
\tlibinput Tapping Enabled (300):\t0
\tlibinput Tapping Enabled Default (301):\t0
\tlibinput Natural Scrolling Enabled (285):\t0
\tlibinput Natural Scrolling Enabled Default (286):\t0
\tlibinput Disable While Typing Enabled (307):\t1
\tlibinput Disable While Typing Enabled Default (308):\t1
\tlibinput Accel Speed (290):\t0.000000
\tlibinput Accel Speed Default (291):\t0.000000
\tDevice Node (270):\t\"/dev/input/event5\"
";

    const LIBINPUT_MOUSE: &str = "\
Device 'Logitech USB Receiver Mouse':
\tDevice Enabled (147):\t1
\tlibinput Natural Scrolling Enabled (285):\t0
\tlibinput Accel Speed (290):\t0.000000
\tlibinput Left Handed Enabled (293):\t0
";

    const SYNAPTICS: &str = "\
Device 'SynPS/2 Synaptics TouchPad':
\tDevice Enabled (147):\t1
\tSynaptics Edges (276):\t1632, 5312, 1575, 4281
\tSynaptics Tap Time (283):\t180
\tSynaptics Scrolling Distance (284):\t-111, -111
";

    #[test]
    fn lists_slave_pointers_only() {
        let names: Vec<(u32, String)> = parse_list(LIST);
        assert_eq!(
            names,
            [
                (11, "SynPS/2 Synaptics TouchPad".into()),
                (12, "TPPS/2 IBM TrackPoint".into()),
                (14, "Logitech USB Receiver Mouse".into())
            ]
        );
    }

    #[test]
    fn reads_driver_features() {
        let pad = device(11, "SynPS/2 Synaptics TouchPad", &parse_props(LIBINPUT_TOUCHPAD));
        assert!(pad.touchpad);
        assert_eq!(
            pad.features,
            PointerFeatures {
                tap_to_click: true,
                natural_scrolling: true,
                pointer_speed: true,
                disable_while_typing: true
            }
        );

        let mouse = device(14, "Logitech USB Receiver Mouse", &parse_props(LIBINPUT_MOUSE));
        assert!(!mouse.touchpad && mouse.features.any());
        assert!(mouse.features.natural_scrolling && mouse.features.pointer_speed && !mouse.features.tap_to_click);

        let synaptics = device(11, "SynPS/2 Synaptics TouchPad", &parse_props(SYNAPTICS));
        assert!(synaptics.touchpad && !synaptics.features.any());
    }

    #[test]
    fn sets_only_the_properties_a_device_has() {
        let config =
            Input { tap_to_click: true, natural_scrolling: true, pointer_speed: 1.7, disable_while_typing: false };
        let mouse = device(14, "Logitech USB Receiver Mouse", &parse_props(LIBINPUT_MOUSE));
        assert_eq!(
            set_props(&mouse, &config),
            [
                ["set-prop", "14", "libinput Natural Scrolling Enabled", "1"].map(String::from),
                ["set-prop", "14", "libinput Accel Speed", "1.000"].map(String::from),
            ]
        );
        let pad = device(11, "SynPS/2 Synaptics TouchPad", &parse_props(LIBINPUT_TOUCHPAD));
        let values: Vec<String> = set_props(&pad, &Input::default()).into_iter().map(|a| a.join("=")).collect();
        assert_eq!(
            values,
            [
                "set-prop=11=libinput Tapping Enabled=1",
                "set-prop=11=libinput Natural Scrolling Enabled=0",
                "set-prop=11=libinput Accel Speed=0.000",
                "set-prop=11=libinput Disable While Typing Enabled=1",
            ]
        );
        let synaptics = device(11, "SynPS/2 Synaptics TouchPad", &parse_props(SYNAPTICS));
        assert!(set_props(&synaptics, &config).is_empty());
    }
}
