use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use mojave_core::notify::{NewNotification, Urgency};
use mojave_core::system::{BatteryInfo, BatteryState};
use mojave_platform::SessionAction;
use tokio::time::sleep;

use crate::daemon::{Daemon, offload};

const BATTERY_POLL: Duration = Duration::from_secs(60);
const IDLE_POLL: Duration = Duration::from_secs(10);
const IDLE_UNSUPPORTED_POLL: Duration = Duration::from_secs(60);
const IDLE_LOCK_FAILURES_REPORTED: u32 = 3;
#[cfg(target_os = "freebsd")]
const OWN_SUSPEND_WINDOW: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Low,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryStep {
    Keep,
    Warn(Level),
    Reset,
}

pub fn critical_percent(low: u32) -> u32 {
    (low / 2).clamp(1, 5)
}

pub fn battery_step(prev: Option<Level>, battery: &BatteryInfo, low: u32) -> BatteryStep {
    let on_battery = !battery.ac_online && matches!(battery.state, BatteryState::Discharging | BatteryState::Unknown);
    if low == 0 || !on_battery {
        return if prev.is_some() { BatteryStep::Reset } else { BatteryStep::Keep };
    }
    let level = if battery.percent <= critical_percent(low) as f32 {
        Some(Level::Critical)
    } else if battery.percent <= low as f32 {
        Some(Level::Low)
    } else {
        None
    };
    match level {
        Some(level) if Some(level) > prev => BatteryStep::Warn(level),
        _ => BatteryStep::Keep,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Idle {
    Active,
    Locked,
    Suspended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleStep {
    Wait,
    Lock,
    Suspend { lock: bool },
}

pub fn idle_step(state: Idle, idle: Duration, lock_minutes: u32, suspend_minutes: u32) -> (Idle, IdleStep) {
    let due = |minutes: u32| minutes != 0 && idle >= Duration::from_secs(u64::from(minutes) * 60);
    let target = if due(suspend_minutes) {
        Idle::Suspended
    } else if due(lock_minutes) {
        Idle::Locked
    } else {
        Idle::Active
    };
    if target <= state {
        return (target, IdleStep::Wait);
    }
    let step = match target {
        Idle::Suspended => IdleStep::Suspend { lock: state < Idle::Locked },
        _ => IdleStep::Lock,
    };
    (target, step)
}

pub fn idle_baseline(raw: Duration, offset: Duration, inhibited: bool) -> (Duration, Duration) {
    if inhibited {
        (Duration::ZERO, raw)
    } else if raw < offset {
        (raw, Duration::ZERO)
    } else {
        (raw - offset, offset)
    }
}

impl Daemon {
    pub fn suspend_locked(&self) -> impl FnOnce() -> mojave_platform::Result<()> + Send + 'static {
        let (p, mark) = (self.platform.clone(), self.own_suspend.clone());
        move || {
            let set = |t| *mark.lock().unwrap_or_else(PoisonError::into_inner) = t;
            set(Some(Instant::now()));
            let result = p.power.session(SessionAction::Suspend);
            if result.is_err() {
                set(None);
            }
            result
        }
    }

    #[cfg(target_os = "freebsd")]
    pub fn take_own_suspend(&self) -> bool {
        let mut mark = self.own_suspend.lock().unwrap_or_else(PoisonError::into_inner);
        mark.take().is_some_and(|t| t.elapsed() < OWN_SUSPEND_WINDOW)
    }

    pub fn report_failure(&self, summary: &str, body: String) {
        eprintln!("mojaved: {summary}: {body}");
        self.notify(NewNotification {
            app: "Power".into(),
            summary: summary.into(),
            body,
            urgency: Urgency::Critical,
            icon: Some("warning".into()),
            ..Default::default()
        });
    }
}

fn low_body(battery: &BatteryInfo) -> String {
    let mut body = format!("{}% remaining", battery.percent.round() as u32);
    if let Some(m) = battery.minutes_remaining {
        let left = if m < 60 { format!("{m}m") } else { format!("{}h {:02}m", m / 60, m % 60) };
        body.push_str(&format!(" · about {left} left"));
    }
    body
}

fn warn(daemon: &Arc<Daemon>, level: Level, battery: &BatteryInfo, replaces: Option<u32>) -> u32 {
    let mut n = NewNotification {
        app: "Power".into(),
        urgency: Urgency::Critical,
        icon: Some("battery".into()),
        replaces,
        ..Default::default()
    };
    match level {
        Level::Low => {
            n.summary = "Battery low".into();
            n.body = low_body(battery);
            daemon.notify(n).id
        }
        Level::Critical => {
            n.summary = "Battery critically low".into();
            n.body = "Plug in now to avoid losing work.".into();
            n.actions = vec![("suspend".into(), "Suspend now".into())];
            let weak = Arc::downgrade(daemon);
            daemon
                .notify_with(n, move |d, key| {
                    if key != "suspend" {
                        return;
                    }
                    let (p, suspend, weak) = (d.platform.clone(), d.suspend_locked(), weak.clone());
                    tokio::spawn(async move {
                        let failure = match offload(move || p.power.session(SessionAction::Lock)).await {
                            Err(e) => Some(format!("The screen didn't lock: {e}")),
                            Ok(()) => offload(suspend).await.err(),
                        };
                        if let (Some(e), Some(d)) = (failure, weak.upgrade()) {
                            d.report_failure("Couldn't suspend", e);
                        }
                    });
                })
                .id
        }
    }
}

pub async fn battery(daemon: Arc<Daemon>) {
    let mut level = None;
    let mut shown: Option<u32> = None;
    loop {
        let p = daemon.platform.clone();
        if let Ok(Some(b)) = tokio::task::spawn_blocking(move || p.power.battery()).await {
            let low = daemon.lock().config.power.low_battery_percent;
            match battery_step(level, &b, low) {
                BatteryStep::Keep => {}
                BatteryStep::Reset => {
                    level = None;
                    if let Some(id) = shown.take() {
                        daemon.dismiss(id);
                    }
                }
                BatteryStep::Warn(l) => {
                    level = Some(l);
                    shown = Some(warn(&daemon, l, &b, shown));
                }
            }
        }
        sleep(BATTERY_POLL).await;
    }
}

pub async fn idle(daemon: Arc<Daemon>) {
    let mut state = Idle::Active;
    let mut reported = false;
    let mut lock_failures = 0u32;
    let mut offset = Duration::ZERO;
    loop {
        let (lock_minutes, suspend_minutes) = {
            let st = daemon.lock();
            (st.config.power.idle_lock_minutes, st.config.power.idle_suspend_minutes)
        };
        let inhibited = !daemon.inhibitors.lock().unwrap_or_else(PoisonError::into_inner).is_empty();
        let mut wait = IDLE_POLL;
        if lock_minutes != 0 || suspend_minutes != 0 {
            let p = daemon.platform.clone();
            match tokio::task::spawn_blocking(move || p.display.idle_time()).await {
                Ok(Some(raw)) => {
                    let idle;
                    (idle, offset) = idle_baseline(raw, offset, inhibited);
                    if inhibited {
                        state = Idle::Active;
                        sleep(wait).await;
                        continue;
                    }
                    let (next, step) = idle_step(state, idle, lock_minutes, suspend_minutes);
                    let lock = matches!(step, IdleStep::Lock | IdleStep::Suspend { lock: true });
                    let p = daemon.platform.clone();
                    if lock && let Err(e) = offload(move || p.power.session(SessionAction::Lock)).await {
                        lock_failures = lock_failures.saturating_add(1);
                        if lock_failures == 1 {
                            eprintln!("mojaved: idle lock: {e}");
                        }
                        if lock_failures == IDLE_LOCK_FAILURES_REPORTED {
                            daemon.report_failure("Couldn't lock the screen automatically", e);
                        }
                    } else {
                        if lock {
                            lock_failures = 0;
                        }
                        state = next;
                        if matches!(step, IdleStep::Suspend { .. })
                            && let Err(e) = offload(daemon.suspend_locked()).await
                        {
                            eprintln!("mojaved: idle suspend: {e}");
                        }
                    }
                }
                Ok(None) => {
                    if !reported {
                        eprintln!("mojaved: idle time is unavailable; automatic lock and suspend are off");
                        reported = true;
                    }
                    wait = IDLE_UNSUPPORTED_POLL;
                }
                Err(_) => {}
            }
        }
        sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batt(percent: f32, state: BatteryState, ac: bool) -> BatteryInfo {
        BatteryInfo { percent, state, minutes_remaining: None, ac_online: ac }
    }

    fn drain(percent: f32) -> BatteryInfo {
        batt(percent, BatteryState::Discharging, false)
    }

    #[test]
    fn critical_threshold_scales_with_low() {
        assert_eq!(critical_percent(15), 5);
        assert_eq!(critical_percent(8), 4);
        assert_eq!(critical_percent(2), 1);
        assert_eq!(critical_percent(1), 1);
        assert_eq!(critical_percent(40), 5);
    }

    #[test]
    fn warns_once_per_level() {
        assert_eq!(battery_step(None, &drain(20.0), 15), BatteryStep::Keep);
        assert_eq!(battery_step(None, &drain(15.0), 15), BatteryStep::Warn(Level::Low));
        assert_eq!(battery_step(Some(Level::Low), &drain(12.0), 15), BatteryStep::Keep);
        assert_eq!(battery_step(Some(Level::Low), &drain(5.0), 15), BatteryStep::Warn(Level::Critical));
        assert_eq!(battery_step(Some(Level::Critical), &drain(3.0), 15), BatteryStep::Keep);
        assert_eq!(battery_step(None, &drain(4.0), 15), BatteryStep::Warn(Level::Critical));
    }

    #[test]
    fn resets_when_charging_full_or_on_ac() {
        for b in [
            batt(10.0, BatteryState::Charging, true),
            batt(100.0, BatteryState::Full, true),
            batt(10.0, BatteryState::Discharging, true),
        ] {
            assert_eq!(battery_step(Some(Level::Low), &b, 15), BatteryStep::Reset);
            assert_eq!(battery_step(None, &b, 15), BatteryStep::Keep);
        }
    }

    #[test]
    fn zero_threshold_disables_warnings() {
        assert_eq!(battery_step(None, &drain(1.0), 0), BatteryStep::Keep);
        assert_eq!(battery_step(Some(Level::Low), &drain(1.0), 0), BatteryStep::Reset);
    }

    #[test]
    fn low_body_formats_minutes_only_when_known() {
        assert_eq!(low_body(&drain(12.0)), "12% remaining");
        let b = BatteryInfo { minutes_remaining: Some(25), ..drain(12.0) };
        assert_eq!(low_body(&b), "12% remaining · about 25m left");
        let b = BatteryInfo { minutes_remaining: Some(185), ..drain(12.0) };
        assert_eq!(low_body(&b), "12% remaining · about 3h 05m left");
    }

    fn mins(m: u64) -> Duration {
        Duration::from_secs(m * 60)
    }

    #[test]
    fn idle_locks_once_then_suspends_with_lock_already_done() {
        let (s, step) = idle_step(Idle::Active, mins(5), 10, 15);
        assert_eq!((s, step), (Idle::Active, IdleStep::Wait));
        let (s, step) = idle_step(s, mins(10), 10, 15);
        assert_eq!((s, step), (Idle::Locked, IdleStep::Lock));
        let (s, step) = idle_step(s, mins(11), 10, 15);
        assert_eq!((s, step), (Idle::Locked, IdleStep::Wait));
        let (s, step) = idle_step(s, mins(15), 10, 15);
        assert_eq!((s, step), (Idle::Suspended, IdleStep::Suspend { lock: false }));
        let (s, step) = idle_step(s, mins(16), 10, 15);
        assert_eq!((s, step), (Idle::Suspended, IdleStep::Wait));
    }

    #[test]
    fn idle_rearms_after_activity() {
        let (s, _) = idle_step(Idle::Suspended, Duration::from_secs(3), 10, 15);
        assert_eq!(s, Idle::Active);
        assert_eq!(idle_step(s, mins(10), 10, 15), (Idle::Locked, IdleStep::Lock));
    }

    #[test]
    fn idle_suspend_locks_first_when_lock_is_disabled_or_later() {
        assert_eq!(idle_step(Idle::Active, mins(15), 0, 15), (Idle::Suspended, IdleStep::Suspend { lock: true }));
        assert_eq!(idle_step(Idle::Active, mins(20), 30, 15), (Idle::Suspended, IdleStep::Suspend { lock: true }));
    }

    #[test]
    fn idle_disabled_thresholds_never_fire() {
        assert_eq!(idle_step(Idle::Active, mins(1000), 0, 0), (Idle::Active, IdleStep::Wait));
        assert_eq!(idle_step(Idle::Active, mins(20), 10, 0), (Idle::Locked, IdleStep::Lock));
    }

    #[test]
    fn idle_time_before_an_inhibitor_release_does_not_count() {
        let mut offset = Duration::ZERO;
        let mut idle;
        (idle, offset) = idle_baseline(mins(90), offset, true);
        assert_eq!((idle, offset), (Duration::ZERO, mins(90)));
        (idle, offset) = idle_baseline(mins(120), offset, true);
        assert_eq!((idle, offset), (Duration::ZERO, mins(120)));
        (idle, offset) = idle_baseline(mins(125), offset, false);
        assert_eq!((idle, offset), (mins(5), mins(120)));
        assert_eq!(idle_step(Idle::Active, idle, 10, 15), (Idle::Active, IdleStep::Wait));
        (idle, offset) = idle_baseline(mins(127), offset, false);
        assert_eq!(idle_step(Idle::Active, idle, 10, 15), (Idle::Active, IdleStep::Wait));
        (idle, offset) = idle_baseline(mins(131), offset, false);
        assert_eq!(idle_step(Idle::Active, idle, 10, 15), (Idle::Locked, IdleStep::Lock));
        (idle, offset) = idle_baseline(Duration::from_secs(2), offset, false);
        assert_eq!((idle, offset), (Duration::from_secs(2), Duration::ZERO));
    }
}
