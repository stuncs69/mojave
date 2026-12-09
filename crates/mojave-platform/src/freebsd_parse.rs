use mojave_core::config::PowerProfile;
use mojave_core::system::{BatteryInfo, BatteryState, WifiNetwork};

pub fn powerd_flags(profile: PowerProfile) -> &'static str {
    match profile {
        PowerProfile::Saver => "-a adaptive -b min",
        PowerProfile::Balanced => "-a hiadaptive -b adaptive",
        PowerProfile::Performance => "-a maximum -b hiadaptive",
    }
}

pub fn profile_from_powerd_flags(flags: &str) -> PowerProfile {
    let mut words = flags.split_whitespace();
    let mut ac = None;
    while let Some(w) = words.next() {
        if w == "-a" {
            ac = words.next();
        } else if let Some(mode) = w.strip_prefix("-a") {
            ac = Some(mode);
        }
    }
    match ac {
        Some("maximum" | "max") => PowerProfile::Performance,
        Some("adaptive" | "adp" | "minimum" | "min") => PowerProfile::Saver,
        _ => PowerProfile::Balanced,
    }
}

pub fn battery(life: i64, minutes: Option<i64>, state: Option<i64>, acline: Option<i64>) -> BatteryInfo {
    let state_bits = state.unwrap_or(0);
    let ac_online = acline == Some(1);
    let percent = life.clamp(0, 100) as f32;
    let state = if state_bits & 1 != 0 {
        BatteryState::Discharging
    } else if state_bits & 2 != 0 {
        BatteryState::Charging
    } else if ac_online && percent >= 95.0 {
        BatteryState::Full
    } else {
        BatteryState::Unknown
    };
    let minutes_remaining =
        minutes.filter(|&m| m > 0 && state == BatteryState::Discharging).and_then(|m| u32::try_from(m).ok());
    BatteryInfo { percent, state, minutes_remaining, ac_online }
}

pub fn mixer(text: &str) -> Option<(f32, bool)> {
    let mut volume = None;
    let mut muted = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "vol.volume" => {
                let channels: Vec<f32> = value.trim().split(':').filter_map(|v| v.trim().parse().ok()).collect();
                if !channels.is_empty() {
                    volume = Some((channels.iter().sum::<f32>() / channels.len() as f32).clamp(0.0, 1.0));
                }
            }
            "vol.mute" => muted = matches!(value.trim(), "1" | "on"),
            _ => {}
        }
    }
    Some((volume?, muted))
}

pub fn sndstat_default(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.starts_with("pcm") && l.trim_end().ends_with(" default"))?;
    let (unit, rest) = line.split_once(':')?;
    let desc = rest.split_once('<').and_then(|(_, r)| r.split_once('>')).map(|(d, _)| d.trim());
    Some(match desc {
        Some(desc) if !desc.is_empty() => format!("{desc} ({unit})"),
        _ => unit.to_owned(),
    })
}

pub fn backlight(text: &str) -> Option<f32> {
    let value = text.trim();
    let value = value.rsplit(':').next()?.trim();
    value.parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0))
}

pub fn signal_quality(dbm: i32) -> u8 {
    (2 * (dbm + 100)).clamp(0, 100) as u8
}

pub fn signal_poll(text: &str) -> Option<u8> {
    text.lines().find_map(|l| l.trim().strip_prefix("RSSI=")).and_then(|v| v.trim().parse().ok()).map(signal_quality)
}

pub fn scan_results(text: &str, current: Option<&str>) -> Vec<WifiNetwork> {
    let mut out: Vec<WifiNetwork> = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [_bssid, _freq, level, flags, ssid] = fields[..] else { continue };
        let Ok(dbm) = level.trim().parse::<i32>() else { continue };
        if ssid.is_empty() || ssid.starts_with("\\x00") {
            continue;
        }
        let ssid = unescape_ssid(ssid);
        let signal = signal_quality(dbm);
        let secured = ["WPA", "RSN", "WEP", "SAE", "OWE"].iter().any(|k| flags.contains(k));
        match out.iter_mut().find(|n| n.ssid == ssid) {
            Some(existing) => {
                if signal > existing.signal {
                    existing.signal = signal;
                }
            }
            None => {
                let connected = current == Some(ssid.as_str());
                out.push(WifiNetwork { ssid, signal, secured, connected, saved: false })
            }
        }
    }
    out.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.ssid.cmp(&b.ssid)));
    out
}

pub fn unescape_ssid(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = if bytes[i] == b'\\' { bytes.get(i + 1).copied() } else { None };
        let (byte, used) = match escaped {
            Some(c @ (b'\\' | b'"')) => (c, 2),
            Some(b'n') => (b'\n', 2),
            Some(b'r') => (b'\r', 2),
            Some(b't') => (b'\t', 2),
            Some(b'e') => (0x1b, 2),
            Some(b'x') => {
                match bytes.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) {
                    Some(v) => (v, 4),
                    None => (b'\\', 1),
                }
            }
            _ => (bytes[i], 1),
        };
        out.push(byte);
        i += used;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn saved_ssids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            fields.next()?.trim().parse::<u32>().ok()?;
            Some(unescape_ssid(fields.next()?))
        })
        .collect()
}

pub fn network_id(text: &str, ssid: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let mut fields = line.split('\t');
        let id = fields.next()?.trim().parse().ok()?;
        (unescape_ssid(fields.next()?) == ssid).then_some(id)
    })
}

pub fn ssid_hex(ssid: &str) -> String {
    ssid.bytes().map(|b| format!("{b:02x}")).collect()
}

pub fn psk_arg(passphrase: &str) -> Option<String> {
    let printable =
        passphrase.len() >= 8 && passphrase.len() <= 63 && passphrase.bytes().all(|b| (0x20..=0x7e).contains(&b));
    if printable {
        Some(format!("\"{passphrase}\""))
    } else if passphrase.len() == 64 && passphrase.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(passphrase.to_owned())
    } else {
        None
    }
}

pub fn wpa_state(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.trim().strip_prefix("wpa_state=")).map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powerd_profiles_round_trip() {
        for p in PowerProfile::ALL {
            assert_eq!(profile_from_powerd_flags(powerd_flags(p)), p);
        }
        assert_eq!(profile_from_powerd_flags(""), PowerProfile::Balanced);
        assert_eq!(profile_from_powerd_flags("-n adaptive -amax"), PowerProfile::Performance);
        assert_eq!(profile_from_powerd_flags("-b min -a adp"), PowerProfile::Saver);
    }

    #[test]
    fn battery_from_sysctls() {
        let b = battery(64, Some(183), Some(1), Some(0));
        assert_eq!(
            (b.percent, b.state, b.minutes_remaining, b.ac_online),
            (64.0, BatteryState::Discharging, Some(183), false)
        );
        let b = battery(80, Some(-1), Some(2), Some(1));
        assert_eq!((b.state, b.minutes_remaining, b.ac_online), (BatteryState::Charging, None, true));
        assert_eq!(battery(100, Some(-1), Some(0), Some(1)).state, BatteryState::Full);
        assert_eq!(battery(60, None, None, None).state, BatteryState::Unknown);
        assert_eq!(battery(-1, None, Some(7), None).percent, 0.0);
    }

    #[test]
    fn mixer_output() {
        assert_eq!(mixer("vol.volume=0.75:0.75\nvol.mute=0\nvol.recsrc=\n"), Some((0.75, false)));
        assert_eq!(mixer("vol.volume=0.60:0.40\nvol.mute=1\n"), Some((0.5, true)));
        assert_eq!(mixer("vol.volume=1.00\n"), Some((1.0, false)));
        assert_eq!(mixer("mixer: no such device\n"), None);
    }

    #[test]
    fn sndstat() {
        let text = "Installed devices:\npcm0: <Realtek ALC257 (Analog)> (play/rec) default\npcm1: <Intel Kaby Lake (HDMI/DP 8ch)> (play)\n";
        assert_eq!(sndstat_default(text).as_deref(), Some("Realtek ALC257 (Analog) (pcm0)"));
        let text = "Installed devices:\npcm0: <HDMI> (play)\npcm1: <USB audio> (play/rec) default\n";
        assert_eq!(sndstat_default(text).as_deref(), Some("USB audio (pcm1)"));
        assert_eq!(sndstat_default("No devices installed.\n"), None);
    }

    #[test]
    fn backlight_output() {
        assert_eq!(backlight("brightness: 75\n"), Some(0.75));
        assert_eq!(backlight("40\n"), Some(0.4));
        assert_eq!(backlight("backlight: No backlight device found\n"), None);
    }

    #[test]
    fn wpa_scan_results() {
        let text = "bssid / frequency / signal level / flags / ssid\n\
            00:11:22:33:44:55\t2437\t-56\t[WPA2-PSK-CCMP][ESS]\tmojave-lab\n\
            00:11:22:33:44:56\t5180\t-48\t[WPA2-PSK-CCMP][ESS]\tmojave-lab\n\
            66:77:88:99:aa:bb\t2412\t-71\t[ESS]\tguest\n\
            66:77:88:99:aa:cc\t2412\t-60\t[WPA2-PSK-CCMP][ESS]\t\n\
            66:77:88:99:aa:dd\t2412\t-90\t[ESS]\t\\x00\\x00\n";
        let nets = scan_results(text, Some("guest"));
        assert_eq!(
            nets,
            vec![
                WifiNetwork { ssid: "mojave-lab".into(), signal: 100, secured: true, connected: false, saved: false },
                WifiNetwork { ssid: "guest".into(), signal: 58, secured: false, connected: true, saved: false },
            ]
        );
    }

    #[test]
    fn wpa_list_networks_and_signal() {
        let text = "network id / ssid / bssid / flags\n0\thome\tany\t[CURRENT]\n1\tcafe annex\tany\t[DISABLED]\n";
        assert_eq!(network_id(text, "cafe annex"), Some(1));
        assert_eq!(network_id(text, "home"), Some(0));
        assert_eq!(network_id(text, "nope"), None);
        assert_eq!(signal_poll("RSSI=-56\nLINKSPEED=144\nNOISE=9999\nFREQUENCY=2437\n"), Some(88));
        assert_eq!(signal_poll("FAIL\n"), None);
    }

    #[test]
    fn wpa_saved_and_escaped_ssids() {
        let text = "network id / ssid / bssid / flags\n0\thome\tany\t[CURRENT]\n1\tcaf\\xc3\\xa9 \\\"x\\\"\tany\t\n";
        assert_eq!(saved_ssids(text), vec!["home".to_owned(), "café \"x\"".to_owned()]);
        assert_eq!(network_id(text, "café \"x\""), Some(1));
        assert_eq!(unescape_ssid("a\\\\b\\x4"), "a\\b\\x4");
        let scan = "00:11:22:33:44:55\t2437\t-56\t[ESS]\tcaf\\xc3\\xa9\n";
        assert_eq!(scan_results(scan, Some("café"))[0].ssid, "café");
        assert!(scan_results(scan, Some("café"))[0].connected);
    }

    #[test]
    fn join_helpers() {
        assert_eq!(ssid_hex("a\"é"), "6122c3a9");
        assert_eq!(psk_arg("hunter22").as_deref(), Some("\"hunter22\""));
        assert_eq!(psk_arg("short"), None);
        assert_eq!(psk_arg(&"a".repeat(64)).as_deref(), Some("a".repeat(64).as_str()));
        assert_eq!(psk_arg(&"g".repeat(64)), None);
        assert_eq!(psk_arg(&"x".repeat(63)).map(|p| p.len()), Some(65));
        assert_eq!(psk_arg("pässword1"), None);
        assert_eq!(wpa_state("bssid=aa\nwpa_state=COMPLETED\nip_address=1.2.3.4\n"), Some("COMPLETED"));
        assert_eq!(wpa_state("wpa_state=SCANNING\n"), Some("SCANNING"));
        assert_eq!(wpa_state("FAIL\n"), None);
    }
}
