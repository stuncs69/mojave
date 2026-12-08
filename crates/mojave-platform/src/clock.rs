use std::time::{SystemTime, UNIX_EPOCH};

use mojave_core::time::LocalTime;

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn now() -> LocalTime {
    from_unix(unix_now() as i64)
}

pub fn from_unix(secs: i64) -> LocalTime {
    let t = secs as libc::time_t;

    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return LocalTime::default();
        }
        tm
    };
    LocalTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        day_of_year: (tm.tm_yday + 1) as u32,
        weekday: tm.tm_wday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        second: tm.tm_sec as u32,
        utc_offset: tm.tm_gmtoff as i32,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn epoch_plus_offset_is_consistent() {
        let t = super::from_unix(86_400 * 365);
        assert!((1970..=1971).contains(&t.year));
        assert!(t.hour < 24 && t.minute < 60);
    }
}
