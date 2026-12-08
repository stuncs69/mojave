#[derive(Debug, Clone, Default, PartialEq)]
pub struct Interface {
    pub name: String,
    pub flags: Vec<String>,
    pub description: Option<String>,
    pub inet: Option<String>,
    pub ssid: Option<String>,
    pub groups: Vec<String>,
    pub media: Option<String>,
    pub status: Option<String>,
}

impl Interface {
    pub fn has_flag(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }

    pub fn is_up(&self) -> bool {
        self.has_flag("UP")
    }

    #[cfg(any(target_os = "freebsd", test))]
    pub fn is_wireless(&self) -> bool {
        self.groups.iter().any(|g| g == "wlan") || self.media.as_deref().is_some_and(|m| m.contains("802.11"))
    }

    pub fn is_linked(&self) -> bool {
        matches!(self.status.as_deref(), Some("active" | "associated"))
    }
}

pub fn parse(text: &str) -> Vec<Interface> {
    let mut out: Vec<Interface> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            let Some((name, rest)) = line.split_once(": ") else { continue };
            let flags = rest
                .strip_prefix("flags=")
                .and_then(|f| Some(&f[f.find('<')? + 1..f.find('>')?]))
                .map(|f| f.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect())
                .unwrap_or_default();
            out.push(Interface { name: name.to_owned(), flags, ..Interface::default() });
            continue;
        }
        let Some(iface) = out.last_mut() else { continue };
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("inet ") {
            if iface.inet.is_none() {
                iface.inet = rest.split_whitespace().next().map(str::to_owned);
            }
        } else if let Some(rest) = line.strip_prefix("ssid ") {
            iface.ssid = Some(parse_ssid(rest)).filter(|s| !s.is_empty());
        } else if let Some(rest) = line.strip_prefix("groups:") {
            iface.groups = rest.split_whitespace().map(str::to_owned).collect();
        } else if let Some(rest) = line.strip_prefix("media:") {
            iface.media = Some(rest.trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("status:") {
            iface.status = Some(rest.trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("description:") {
            iface.description = Some(rest.trim().to_owned()).filter(|d| !d.is_empty());
        }
    }
    out
}

fn parse_ssid(rest: &str) -> String {
    match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or(quoted, |(ssid, _)| ssid).to_owned(),
        None => rest
            .split_once(" channel ")
            .map_or_else(|| rest.split_whitespace().next().unwrap_or_default(), |(ssid, _)| ssid)
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREEBSD: &str = "\
em0: flags=8863<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST> metric 0 mtu 1500
\toptions=481249b<RXCSUM,TXCSUM,VLAN_MTU,VLAN_HWTAGGING,VLAN_HWCSUM,LRO,WOL_MAGIC,VLAN_HWFILTER,NOMAP>
\tether 54:e1:ad:11:22:33
\tmedia: Ethernet autoselect
\tstatus: no carrier
\tnd6 options=29<PERFORMNUD,IFDISABLED,AUTO_LINKLOCAL>
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> metric 0 mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
\tgroups: lo
wlan0: flags=8843<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST> metric 0 mtu 1500
\tether 00:21:6a:aa:bb:cc
\tinet 192.168.40.23 netmask 0xffffff00 broadcast 192.168.40.255
\tgroups: wlan
\tssid \"Cafe Annex\" channel 6 (2437 MHz 11g ht/20) bssid 00:11:22:33:44:55
\tregdomain FCC country US authmode WPA2/802.11i privacy ON
\tparent interface: iwm0
\tmedia: IEEE 802.11 Wireless Ethernet MCS mode 11ng
\tstatus: associated
";

    #[test]
    fn parses_freebsd_interfaces() {
        let ifaces = parse(FREEBSD);
        assert_eq!(ifaces.len(), 3);
        let em0 = &ifaces[0];
        assert!(em0.is_up() && !em0.is_linked() && !em0.is_wireless());
        assert_eq!(em0.inet, None);
        assert!(ifaces[1].has_flag("LOOPBACK"));
        let wlan = &ifaces[2];
        assert!(wlan.is_wireless() && wlan.is_linked());
        assert_eq!(wlan.ssid.as_deref(), Some("Cafe Annex"));
        assert_eq!(wlan.inet.as_deref(), Some("192.168.40.23"));
    }

    #[test]
    fn parses_unquoted_ssid_and_macos_layout() {
        let text = "\
wlan0: flags=8843<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST> metric 0 mtu 1500
\tssid home channel 11 (2462 MHz 11g) bssid 00:11:22:33:44:55
\tstatus: associated
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet6 fe80::1%en0 prefixlen 64 secured scopeid 0xb
\tinet 192.168.0.253 netmask 0xffffff00 broadcast 192.168.0.255
\tinet 10.0.0.2 netmask 0xff000000
\tmedia: autoselect
\tstatus: active
";
        let ifaces = parse(text);
        assert_eq!(ifaces[0].ssid.as_deref(), Some("home"));
        assert_eq!(ifaces[1].inet.as_deref(), Some("192.168.0.253"));
        assert!(ifaces[1].is_linked() && !ifaces[1].is_wireless());
    }
}
