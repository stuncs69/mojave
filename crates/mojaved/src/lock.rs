use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use mojave_core::config::PowerProfile;
use mojave_core::system::BatteryInfo;
use mojave_platform::screenlock::{self, PROGRAM, Started, State};
use mojave_platform::{Platform, PlatformError, Power, Result, SessionAction};

const READY_TIMEOUT: Duration = Duration::from_secs(5);
const STARTUP_LIMIT: Duration = Duration::from_secs(20);
const STABLE: Duration = Duration::from_secs(10);
const YOUNG_DEATHS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Done,
    Relaunch,
    GiveUp,
}

pub fn after_exit(unlocked: bool, lived: Duration, young: u32) -> (Next, u32) {
    if unlocked {
        return (Next::Done, 0);
    }
    let young = if lived < STABLE { young + 1 } else { 0 };
    (if young >= YOUNG_DEATHS { Next::GiveUp } else { Next::Relaunch }, young)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Unlocked,
    Starting,
    Locked,
}

struct Shared {
    phase: Phase,
    error: Option<String>,
}

struct Locker {
    shared: Mutex<Shared>,
    changed: Condvar,
}

impl Locker {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, phase: Phase, error: Option<String>) {
        *self.shared() = Shared { phase, error };
        self.changed.notify_all();
    }

    fn start(self: &Arc<Self>, shared: &mut Shared) -> Result<()> {
        if shared.phase != Phase::Unlocked {
            return Ok(());
        }
        let me = self.clone();
        thread::Builder::new().name("mojave-lock-supervisor".into()).spawn(move || me.episode())?;
        *shared = Shared { phase: Phase::Starting, error: None };
        Ok(())
    }

    fn lock(self: &Arc<Self>) -> Result<()> {
        let mut shared = self.shared();
        self.start(&mut shared)?;
        let (shared, _) = self
            .changed
            .wait_timeout_while(shared, READY_TIMEOUT, |s| s.phase == Phase::Starting)
            .unwrap_or_else(PoisonError::into_inner);
        match (shared.phase, &shared.error) {
            (Phase::Starting, _) => Err(PlatformError::Command("the lock screen is still starting".into())),
            (_, Some(e)) => Err(PlatformError::Command(e.clone())),
            _ => Ok(()),
        }
    }

    fn episode(&self) {
        let path = screenlock::state_path();
        let mut young = 0;
        loop {
            let started = Instant::now();
            let result = self.instance(&path);
            let next;
            (next, young) = after_exit(result.is_ok(), started.elapsed(), young);
            if let Err(why) = &result {
                eprintln!("mojaved: lock screen: {why}");
            }
            match next {
                Next::Done => return self.set(Phase::Unlocked, None),
                Next::Relaunch => {
                    eprintln!("mojaved: locking the screen again");
                    self.set(Phase::Starting, None);
                }
                Next::GiveUp => {
                    eprintln!("mojaved: {PROGRAM} keeps failing; locking with slock or xlock instead");
                    let error = screenlock::fallback().err().map(|e| format!("locking the screen: {e}"));
                    if let Some(e) = &error {
                        eprintln!("mojaved: {e}");
                    }
                    return self.set(Phase::Unlocked, error);
                }
            }
        }
    }

    fn instance(&self, path: &Path) -> std::result::Result<(), String> {
        let mut launch = screenlock::launch().map_err(|e| e.to_string())?;
        let started = match launch.ready(STARTUP_LIMIT).map_err(|e| e.to_string())? {
            Some(started) => started,
            None => {
                launch.kill();
                return Err(format!("{PROGRAM} did not cover the screen within {}s", STARTUP_LIMIT.as_secs()));
            }
        };
        self.set(Phase::Locked, None);
        let abandoned = screenlock::wait_released(path).map_err(|e| format!("watching {}: {e}", path.display()));
        let status = match started {
            Started::Locked => launch.wait().ok(),
            Started::AlreadyLocked => None,
        };
        match (abandoned?, status) {
            (false, _) => Ok(()),
            (true, Some(status)) => Err(format!("{PROGRAM} exited ({status}) before an unlock")),
            (true, None) => Err("the screen locker exited before an unlock".into()),
        }
    }
}

struct Supervised {
    inner: Arc<dyn Power>,
    locker: Arc<Locker>,
}

impl Power for Supervised {
    fn battery(&self) -> Option<BatteryInfo> {
        self.inner.battery()
    }

    fn profile(&self) -> PowerProfile {
        self.inner.profile()
    }

    fn set_profile(&self, profile: PowerProfile) -> Result<()> {
        self.inner.set_profile(profile)
    }

    fn session(&self, action: SessionAction) -> Result<()> {
        match action {
            SessionAction::Lock => self.locker.lock(),
            other => self.inner.session(other),
        }
    }
}

pub fn supervise(platform: Platform) -> Platform {
    if !screenlock::available() {
        return platform;
    }
    let locker = Arc::new(Locker {
        shared: Mutex::new(Shared { phase: Phase::Unlocked, error: None }),
        changed: Condvar::new(),
    });
    if let Ok(State::Free { abandoned: true }) = screenlock::probe(&screenlock::state_path()) {
        eprintln!("mojaved: the screen was locked when its locker went away; locking again");
        let mut shared = locker.shared();
        if let Err(e) = locker.start(&mut shared) {
            eprintln!("mojaved: locking the screen: {e}");
        }
    }
    let power = Arc::new(Supervised { inner: platform.power.clone(), locker });
    Platform { power, ..platform }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_secs(1);
    const LONG: Duration = Duration::from_secs(600);

    #[test]
    fn an_unlock_ends_the_episode() {
        assert_eq!(after_exit(true, SHORT, 2), (Next::Done, 0));
        assert_eq!(after_exit(true, LONG, 0), (Next::Done, 0));
    }

    #[test]
    fn a_locker_that_dies_is_started_again() {
        assert_eq!(after_exit(false, SHORT, 0), (Next::Relaunch, 1));
        assert_eq!(after_exit(false, SHORT, 1), (Next::Relaunch, 2));
        assert_eq!(after_exit(false, LONG, 2), (Next::Relaunch, 0), "a long-lived one resets the count");
    }

    #[test]
    fn a_locker_that_keeps_dying_young_gives_way_to_the_fallback() {
        assert_eq!(after_exit(false, SHORT, 2), (Next::GiveUp, 3));
    }
}
