pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    match u {
        0 => format!("{n} B"),
        _ if v >= 100.0 => format!("{v:.0} {}", UNITS[u]),
        _ if v >= 10.0 => format!("{v:.1} {}", UNITS[u]),
        _ => format!("{v:.2} {}", UNITS[u]),
    }
}

pub fn rate(bps: u64) -> String {
    let v = bps as f64;
    if v < 1000.0 {
        format!("{bps} B/s")
    } else if v < 1e6 {
        format!("{:.1} kB/s", v / 1e3)
    } else {
        format!("{:.1} MB/s", v / 1e6)
    }
}

pub fn minutes(m: u32) -> String {
    if m < 60 { format!("{m}m") } else { format!("{}h {:02}m", m / 60, m % 60) }
}

pub fn uptime(secs: u64) -> String {
    let m = secs / 60;
    let (d, h) = (m / 1440, (m / 60) % 24);
    if d > 0 { format!("{d}d {h:02}h") } else { minutes(m as u32) }
}

pub fn hhmm(minute: f64) -> String {
    let m = minute.rem_euclid(1440.0) as u32;
    format!("{:02}:{:02}", m / 60, m % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024 + 300 * 1024 * 1024), "5.29 GiB");
        assert_eq!(rate(12_400), "12.4 kB/s");
        assert_eq!(minutes(185), "3h 05m");
        assert_eq!(uptime(2 * 86_400 + 3 * 3600), "2d 03h");
        assert_eq!(hhmm(1445.0), "00:05");
    }
}
