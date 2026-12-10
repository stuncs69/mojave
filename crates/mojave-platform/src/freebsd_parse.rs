use mojave_core::config::PowerProfile;
use mojave_core::system::{AudioOutput, BatteryInfo, BatteryState, WifiNetwork, WifiSecurity};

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

struct Pcm<'a> {
    unit: &'a str,
    desc: &'a str,
    play: bool,
    default: bool,
}

fn pcms(text: &str) -> impl Iterator<Item = Pcm<'_>> {
    text.lines().filter_map(|line| {
        let (unit, rest) = line.split_once(':')?;
        pcm_unit(unit)?;
        let (desc, tail) = rest.split_once('<').and_then(|(_, r)| r.rsplit_once('>')).unwrap_or(("", rest));
        let mode = tail.split_once('(').and_then(|(_, m)| m.split_once(')')).map(|(m, _)| m);
        let play = mode.is_none_or(|m| {
            m.contains("play") || m.split_once('p').is_some_and(|(n, _)| n.parse::<u32>().is_ok_and(|n| n > 0))
        });
        let default = tail.split(|c: char| c.is_whitespace() || c == '(' || c == ')').any(|t| t == "default");
        Some(Pcm { unit, desc: desc.trim(), play, default })
    })
}

pub fn pcm_unit(id: &str) -> Option<u32> {
    id.strip_prefix("pcm").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

pub fn sndstat_default(text: &str) -> Option<String> {
    let pcm = pcms(text).find(|p| p.default)?;
    Some(if pcm.desc.is_empty() { pcm.unit.to_owned() } else { format!("{} ({})", pcm.desc, pcm.unit) })
}

pub fn sndstat_outputs(text: &str) -> Vec<AudioOutput> {
    let pcms: Vec<Pcm> = pcms(text).filter(|p| p.play).collect();
    pcms.iter()
        .map(|p| {
            let shared = pcms.iter().filter(|o| o.desc == p.desc).count() > 1;
            let name = match p.desc {
                "" => p.unit.to_owned(),
                desc if shared => format!("{desc} ({})", p.unit),
                desc => desc.to_owned(),
            };
            AudioOutput { id: p.unit.to_owned(), name, default: p.default }
        })
        .collect()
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
        let security = wifi_security(flags);
        match out.iter_mut().find(|n| n.ssid == ssid) {
            Some(existing) => {
                if signal > existing.signal {
                    existing.signal = signal;
                }
            }
            None => {
                let connected = current == Some(ssid.as_str());
                out.push(WifiNetwork { ssid, signal, security, connected, saved: false })
            }
        }
    }
    out.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.ssid.cmp(&b.ssid)));
    out
}

pub fn wifi_security(flags: &str) -> WifiSecurity {
    let (mut psk, mut sae, mut owe, mut eap, mut wep) = (false, false, false, false, false);
    for token in flags.split(['[', ']']) {
        wep |= token == "WEP";
        let Some(rest) = token.strip_prefix("WPA").or_else(|| token.strip_prefix("RSN")) else { continue };
        let words: Vec<&str> = rest.split(['-', '+', '/']).collect();
        let has = |w| words.contains(&w);
        let (p, s, o) = (has("PSK"), has("SAE"), has("OWE"));
        (psk, sae, owe) = (psk | p, sae | s, owe | o);
        eap |= !(p || s || o);
    }
    match (psk, sae) {
        (true, true) => WifiSecurity::PskSae,
        (false, true) => WifiSecurity::Sae,
        (true, false) => WifiSecurity::Psk,
        _ if owe => WifiSecurity::Owe,
        _ if eap => WifiSecurity::Enterprise,
        _ if wep => WifiSecurity::Wep,
        _ => WifiSecurity::Open,
    }
}

pub fn network_fields(
    ssid: &str,
    security: WifiSecurity,
    psk: Option<&str>,
    caps: &str,
) -> Result<Vec<(&'static str, String)>, String> {
    let can = |akm| caps.split_whitespace().any(|c| c == akm);
    let (key_mgmt, pmf) = match security {
        WifiSecurity::Open => ("NONE", None),
        WifiSecurity::Owe if can("OWE") => ("OWE", Some("2")),
        WifiSecurity::Psk => ("WPA-PSK", None),
        WifiSecurity::PskSae if can("SAE") => ("WPA-PSK SAE", Some("1")),
        WifiSecurity::PskSae => ("WPA-PSK", None),
        WifiSecurity::Sae if can("SAE") => ("SAE", Some("2")),
        WifiSecurity::Owe => {
            return Err(format!("`{ssid}` uses Enhanced Open, which this Wi-Fi driver doesn't support."));
        }
        WifiSecurity::Sae => {
            return Err(format!(
                "`{ssid}` only allows WPA3, which this Wi-Fi driver doesn't support. Turn on WPA2/WPA3 mode on the router."
            ));
        }
        WifiSecurity::Wep | WifiSecurity::Enterprise => {
            return Err(format!("`{ssid}` {}", security.unsupported().unwrap_or_default()));
        }
    };
    let mut fields = vec![("ssid", ssid_hex(ssid)), ("key_mgmt", key_mgmt.to_owned())];
    fields.extend(pmf.map(|p| ("ieee80211w", p.to_owned())));
    if security.needs_password() {
        let psk = psk.ok_or_else(|| format!("`{ssid}` needs a password"))?;
        if key_mgmt == "SAE" && !psk.starts_with('"') {
            return Err("WPA3 networks need the passphrase, not a 64-digit hex key.".into());
        }
        fields.push(("psk", psk.to_owned()));
    }
    Ok(fields)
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

pub fn network_ids(text: &str, ssid: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let id = fields.next()?.trim();
            id.parse::<u32>().ok()?;
            (unescape_ssid(fields.next()?) == ssid).then(|| id.to_owned())
        })
        .collect()
}

pub fn temp_disabled(text: &str, id: &str) -> bool {
    text.lines().any(|line| {
        let mut fields = line.split('\t');
        fields.next().map(str::trim) == Some(id) && fields.nth(2).is_some_and(|f| f.contains("[TEMP-DISABLED]"))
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

pub fn status_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')).map(str::trim)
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

    fn out(id: &str, name: &str, default: bool) -> AudioOutput {
        AudioOutput { id: id.into(), name: name.into(), default }
    }

    #[test]
    fn sndstat_outputs_skip_recording_only_devices_and_name_shared_ports() {
        let text = "Installed devices:\n\
            pcm0: <Realtek ALC257 (Analog 2.0+HP/2.0)> (play/rec) default\n\
            pcm1: <Intel Kaby Lake (HDMI/DP 8ch)> (play)\n\
            pcm2: <Intel Kaby Lake (HDMI/DP 8ch)> (play)\n\
            pcm3: <USB audio> (rec)\n\
            No devices installed from userspace.\n";
        assert_eq!(
            sndstat_outputs(text),
            [
                out("pcm0", "Realtek ALC257 (Analog 2.0+HP/2.0)", true),
                out("pcm1", "Intel Kaby Lake (HDMI/DP 8ch) (pcm1)", false),
                out("pcm2", "Intel Kaby Lake (HDMI/DP 8ch) (pcm2)", false),
            ]
        );
        assert_eq!(sndstat_outputs("No devices installed.\n"), []);
    }

    #[test]
    fn sndstat_outputs_verbose() {
        let text = "Installed devices:\n\
            pcm0: <Realtek ALC257 (Analog 2.0+HP/2.0)> at nid 20,33 and 18 on hdaa0 kld snd_hda [MPSAFE] (1p:2v/1r:1v channels duplex)\n\
            \tsnddev flags=0x2e6<AUTOVCHAN,SOFTPCMVOL,BUSY,MPSAFE,REGISTERED,VPC>\n\
            \tpcm0:virtual:dsp0.vp0: spd 48000, fmt 0x00200010, flags 0x00000000\n\
            pcm1: <Logitech USB Headset> at ? kld snd_uaudio [MPSAFE] (1p:1v/1r:1v channels duplex default)\n\
            pcm2: <USB Microphone> at ? kld snd_uaudio [MPSAFE] (0p:0v/1r:1v channels)\n\
            Installed devices from userspace:\n\
            dsp: <Virtual OSS> (play/rec)\n";
        assert_eq!(
            sndstat_outputs(text),
            [out("pcm0", "Realtek ALC257 (Analog 2.0+HP/2.0)", false), out("pcm1", "Logitech USB Headset", true)]
        );
        assert_eq!(sndstat_default(text).as_deref(), Some("Logitech USB Headset (pcm1)"));
    }

    #[test]
    fn pcm_units() {
        assert_eq!(pcm_unit("pcm12"), Some(12));
        assert_eq!(pcm_unit("pcm"), None);
        assert_eq!(pcm_unit("pcm+1"), None);
        assert_eq!(pcm_unit("dsp0"), None);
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
                WifiNetwork {
                    ssid: "mojave-lab".into(),
                    signal: 100,
                    security: WifiSecurity::Psk,
                    connected: false,
                    saved: false
                },
                WifiNetwork {
                    ssid: "guest".into(),
                    signal: 58,
                    security: WifiSecurity::Open,
                    connected: true,
                    saved: false
                },
            ]
        );
    }

    #[test]
    fn wpa_security_from_scan_flags() {
        let text = "bssid / frequency / signal level / flags / ssid\n\
            a0:00:00:00:00:01\t2437\t-50\t[WPA2-PSK-CCMP][ESS]\thome\n\
            a0:00:00:00:00:02\t2412\t-52\t[WPA-PSK-TKIP][WPA2-PSK-CCMP+TKIP][WPS][ESS]\tolder\n\
            a0:00:00:00:00:03\t5180\t-54\t[WPA2-PSK+SAE-CCMP][ESS]\tmixed\n\
            a0:00:00:00:00:04\t5200\t-56\t[WPA2-SAE-CCMP][ESS]\twpa3\n\
            a0:00:00:00:00:05\t5745\t-58\t[WPA2-PSK+SAE+FT/PSK+FT/SAE-CCMP][ESS]\tmesh-ft\n\
            a0:00:00:00:00:06\t5260\t-60\t[WPA2-SAE-EXT-KEY-GCMP-256][ESS]\twifi7\n\
            a0:00:00:00:00:07\t2462\t-62\t[WPA2-EAP-CCMP][ESS]\teduroam\n\
            a0:00:00:00:00:08\t5500\t-64\t[WPA2-EAP-SUITE-B-192-GCMP-256][ESS]\tcorp\n\
            a0:00:00:00:00:09\t2437\t-66\t[WPA2-OWE-CCMP][ESS]\tcafe-secure\n\
            a0:00:00:00:00:0a\t2437\t-68\t[ESS][OWE-TRANS]\tcafe\n\
            a0:00:00:00:00:0b\t2412\t-70\t[WEP][ESS]\tattic\n\
            a0:00:00:00:00:0c\t2412\t-72\t[WPA2-PSK-SHA256-CCMP][ESS]\tpmf\n\
            a0:00:00:00:00:0d\t2412\t-74\t[ESS]\tlibrary\n";
        let got: Vec<(String, WifiSecurity)> =
            scan_results(text, None).into_iter().map(|n| (n.ssid, n.security)).collect();
        use WifiSecurity::*;
        let want = [
            ("home", Psk),
            ("older", Psk),
            ("mixed", PskSae),
            ("wpa3", Sae),
            ("mesh-ft", PskSae),
            ("wifi7", Sae),
            ("eduroam", Enterprise),
            ("corp", Enterprise),
            ("cafe-secure", Owe),
            ("cafe", Open),
            ("attic", Wep),
            ("pmf", Psk),
            ("library", Open),
        ];
        assert_eq!(got, want.map(|(s, k)| (s.to_owned(), k)));
        assert_eq!(wifi_security("[WPA2-EAP+PSK-CCMP][ESS]"), Psk);
    }

    #[test]
    fn wpa_network_fields_per_security() {
        use WifiSecurity::*;
        let bsd = "NONE IEEE8021X WPA-EAP WPA-PSK\n";
        let full = "NONE IEEE8021X WPA-EAP WPA-PSK WPA-EAP-SUITE-B-192 OWE DPP SAE\n";
        let psk = Some("\"hunter22\"");
        let fields = |sec, psk, caps| {
            network_fields("lab", sec, psk, caps)
                .map(|f| f.into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>())
        };
        assert_eq!(fields(Open, None, bsd).unwrap(), ["ssid=6c6162", "key_mgmt=NONE"]);
        assert_eq!(fields(Open, psk, bsd).unwrap(), ["ssid=6c6162", "key_mgmt=NONE"]);
        assert_eq!(fields(Psk, psk, bsd).unwrap(), ["ssid=6c6162", "key_mgmt=WPA-PSK", "psk=\"hunter22\""]);
        assert_eq!(fields(PskSae, psk, bsd).unwrap(), ["ssid=6c6162", "key_mgmt=WPA-PSK", "psk=\"hunter22\""]);
        assert_eq!(
            fields(PskSae, psk, full).unwrap(),
            ["ssid=6c6162", "key_mgmt=WPA-PSK SAE", "ieee80211w=1", "psk=\"hunter22\""]
        );
        assert_eq!(
            fields(Sae, psk, full).unwrap(),
            ["ssid=6c6162", "key_mgmt=SAE", "ieee80211w=2", "psk=\"hunter22\""]
        );
        assert_eq!(fields(Owe, None, full).unwrap(), ["ssid=6c6162", "key_mgmt=OWE", "ieee80211w=2"]);
        assert!(fields(Sae, psk, bsd).unwrap_err().contains("only allows WPA3"));
        let hex = "a".repeat(64);
        assert!(fields(Sae, Some(&hex), full).unwrap_err().contains("passphrase"));
        assert!(fields(Owe, None, bsd).unwrap_err().contains("Enhanced Open"));
        assert!(fields(Wep, psk, full).unwrap_err().contains("WEP"));
        assert!(fields(Enterprise, psk, full).unwrap_err().contains("Enterprise"));
        assert!(fields(Psk, None, full).unwrap_err().contains("needs a password"));
    }

    #[test]
    fn wpa_list_networks_and_signal() {
        let text = "network id / ssid / bssid / flags\n0\thome\tany\t[CURRENT]\n1\tcafe annex\tany\t[DISABLED]\n\
            2\thome\tany\t[TEMP-DISABLED]\n";
        assert_eq!(network_ids(text, "cafe annex"), ["1"]);
        assert_eq!(network_ids(text, "home"), ["0", "2"]);
        assert!(network_ids(text, "nope").is_empty());
        assert!(temp_disabled(text, "2"));
        assert!(!temp_disabled(text, "1"));
        assert!(!temp_disabled(text, "0"));
        assert_eq!(signal_poll("RSSI=-56\nLINKSPEED=144\nNOISE=9999\nFREQUENCY=2437\n"), Some(88));
        assert_eq!(signal_poll("FAIL\n"), None);
    }

    #[test]
    fn wpa_saved_and_escaped_ssids() {
        let text = "network id / ssid / bssid / flags\n0\thome\tany\t[CURRENT]\n1\tcaf\\xc3\\xa9 \\\"x\\\"\tany\t\n";
        assert_eq!(saved_ssids(text), vec!["home".to_owned(), "café \"x\"".to_owned()]);
        assert_eq!(network_ids(text, "café \"x\""), ["1"]);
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
        let status = "bssid=aa\nid=3\nssid=lab\nwpa_state=COMPLETED\nip_address=1.2.3.4\n";
        assert_eq!(status_field(status, "wpa_state"), Some("COMPLETED"));
        assert_eq!(status_field(status, "id"), Some("3"));
        assert_eq!(status_field("wpa_state=SCANNING\n", "wpa_state"), Some("SCANNING"));
        assert_eq!(status_field("FAIL\n", "wpa_state"), None);
    }
}
