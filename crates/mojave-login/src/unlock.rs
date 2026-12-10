use std::convert::Infallible;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use mojave_core::greet::{self, AuthMessageType};
use mojave_core::unlock::{self, UnlockRequest, UnlockResponse};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use crate::pam::{Conversation, Pam};

pub const PAM_SERVICE: &str = "mojave-unlock";
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const FREE_FAILURES: u32 = 3;
const MAX_DELAY: Duration = Duration::from_secs(30);

pub struct Session {
    pub uid: u32,
    pub user: String,
    pub tty: String,
}

pub enum Checker {
    Pam,
    Mock(String),
}

pub fn permitted(peer_uid: u32, session_uid: u32) -> bool {
    peer_uid == session_uid
}

pub fn delay_after(base: Duration, failures: u32) -> Duration {
    let doublings = failures.saturating_sub(FREE_FAILURES).min(8);
    (base * (1 << doublings)).min(MAX_DELAY.max(base))
}

pub struct Limiter {
    base: Duration,
    failures: u32,
    until: Option<Instant>,
}

impl Limiter {
    pub fn new(base: Duration) -> Self {
        Limiter { base, failures: 0, until: None }
    }

    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.until.map(|u| u.saturating_duration_since(now)).filter(|d| !d.is_zero())
    }

    pub fn failed(&mut self, now: Instant) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let delay = delay_after(self.base, self.failures);
        self.until = Some(now + delay);
        delay
    }

    pub fn succeeded(&mut self) {
        self.failures = 0;
        self.until = None;
    }
}

fn secs(d: Duration) -> u32 {
    u32::try_from(d.as_millis().div_ceil(1000)).unwrap_or(u32::MAX)
}

fn error(message: &str) -> UnlockResponse {
    UnlockResponse::Error { message: message.into() }
}

enum Check {
    Rejected,
    Error(String),
}

struct Password(Option<String>);

impl Conversation for Password {
    fn ask(&mut self, kind: AuthMessageType, _text: &str) -> Option<String> {
        if kind == AuthMessageType::Secret { self.0.take() } else { None }
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            unlock::wipe(p);
        }
    }
}

fn check_pam(user: &str, tty: &str, password: String) -> Result<(), Check> {
    let mut pam = Pam::start(PAM_SERVICE, user, Box::new(Password(Some(password)))).map_err(Check::Error)?;
    pam.set_tty(tty).map_err(Check::Error)?;
    pam.authenticate().map_err(|_| Check::Rejected)?;
    if pam.user().ok().as_deref() != Some(user) {
        return Err(Check::Rejected);
    }
    pam.refresh_credentials();
    Ok(())
}

async fn read_request(stream: &mut UnixStream) -> io::Result<UnlockRequest> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let mut payload = vec![0u8; unlock::request_len(header)?];
    let read = stream.read_exact(&mut payload).await;
    let req = read.and_then(|_| greet::decode_payload(&payload));
    payload.fill(0);
    req
}

pub struct Service {
    listener: UnixListener,
    session: Session,
    checker: Checker,
    limiter: Limiter,
}

impl Service {
    pub fn bind(path: &Path, session: Session, checker: Checker, base_delay: Duration) -> io::Result<Service> {
        let _ = fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;
        Ok(Service { listener, session, checker, limiter: Limiter::new(base_delay) })
    }

    pub async fn serve(mut self) -> Infallible {
        loop {
            match self.listener.accept().await {
                Ok((stream, _)) => self.handle(stream).await,
                Err(e) => {
                    eprintln!("mojave-login: unlock: accepting: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    async fn handle(&mut self, mut stream: UnixStream) {
        let resp = match stream.peer_cred() {
            Ok(cred) if permitted(cred.uid(), self.session.uid) => {
                match tokio::time::timeout(READ_TIMEOUT, read_request(&mut stream)).await {
                    Ok(Ok(UnlockRequest::Verify { password })) => self.verify(password).await,
                    Ok(Err(_)) | Err(_) => error("invalid request"),
                }
            }
            Ok(cred) => {
                eprintln!("mojave-login: unlock: refused uid {}", cred.uid());
                error("not your session")
            }
            Err(e) => {
                eprintln!("mojave-login: unlock: peer credentials: {e}");
                return;
            }
        };
        let _ = stream.write_all(&greet::encode_frame(&resp)).await;
    }

    async fn verify(&mut self, password: String) -> UnlockResponse {
        if let Some(left) = self.limiter.remaining(Instant::now()) {
            unlock::wipe(password);
            return UnlockResponse::Wait { retry_in: secs(left) };
        }
        let checked = match &self.checker {
            Checker::Mock(expected) => {
                let ok = password == *expected;
                unlock::wipe(password);
                if ok { Ok(()) } else { Err(Check::Rejected) }
            }
            Checker::Pam => {
                let (user, tty) = (self.session.user.clone(), self.session.tty.clone());
                tokio::task::spawn_blocking(move || check_pam(&user, &tty, password))
                    .await
                    .unwrap_or_else(|e| Err(Check::Error(e.to_string())))
            }
        };
        match checked {
            Ok(()) => {
                self.limiter.succeeded();
                UnlockResponse::Success
            }
            Err(Check::Rejected) => UnlockResponse::Failed { retry_in: secs(self.limiter.failed(Instant::now())) },
            Err(Check::Error(message)) => {
                eprintln!("mojave-login: unlock: {message}");
                UnlockResponse::Error { message }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream as StdStream;

    #[test]
    fn only_the_session_uid_may_ask() {
        assert!(permitted(1001, 1001));
        assert!(!permitted(1002, 1001));
        assert!(!permitted(0, 1001));
        assert!(!permitted(1001, 0));
    }

    #[test]
    fn delay_doubles_after_the_free_failures_up_to_the_cap() {
        let base = Duration::from_secs(2);
        let delays: Vec<u64> = (1..=8).map(|n| delay_after(base, n).as_secs()).collect();
        assert_eq!(delays, [2, 2, 2, 4, 8, 16, 30, 30]);
        assert_eq!(delay_after(base, u32::MAX), MAX_DELAY);
        assert_eq!(delay_after(Duration::ZERO, 50), Duration::ZERO);
    }

    #[test]
    fn limiter_refuses_until_the_delay_passed_and_success_resets_it() {
        let t0 = Instant::now();
        let mut l = Limiter::new(Duration::from_secs(2));
        assert_eq!(l.remaining(t0), None);
        for _ in 0..4 {
            l.failed(t0);
        }
        assert_eq!(l.remaining(t0), Some(Duration::from_secs(4)));
        assert_eq!(l.remaining(t0 + Duration::from_secs(3)), Some(Duration::from_secs(1)));
        assert_eq!(l.remaining(t0 + Duration::from_secs(4)), None);
        l.succeeded();
        assert_eq!(l.remaining(t0), None);
        assert_eq!(l.failed(t0), Duration::from_secs(2));
    }

    #[test]
    fn retry_in_rounds_up() {
        assert_eq!(secs(Duration::from_millis(1)), 1);
        assert_eq!(secs(Duration::from_secs(2)), 2);
        assert_eq!(secs(Duration::ZERO), 0);
    }

    fn call(path: &Path, password: &str) -> UnlockResponse {
        unlock::verify(path, password.into(), Duration::from_secs(5)).unwrap()
    }

    fn with_service<T: Send + 'static>(name: &str, base: Duration, client: fn(&Path) -> T) -> T {
        let dir = std::env::temp_dir().join(format!("mojave-login-unlock-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("unlock.sock");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let out = rt.block_on(async {
            let session = Session { uid: unsafe { libc::getuid() }, user: "me".into(), tty: ":0".into() };
            let service = Service::bind(&path, session, Checker::Mock("mojave".into()), base).unwrap();
            let p = path.clone();
            let client = tokio::task::spawn_blocking(move || client(&p));
            tokio::select! {
                never = service.serve() => match never {},
                r = client => r.unwrap(),
            }
        });
        fs::remove_dir_all(&dir).unwrap();
        out
    }

    #[test]
    fn service_backs_off_without_checking_and_bounds_requests() {
        let (mode, wrong, early, oversized) = with_service("backoff", Duration::from_secs(60), |path| {
            let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
            let (wrong, early) = (call(path, "wrong"), call(path, "mojave"));
            let mut s = StdStream::connect(path).unwrap();
            std::io::Write::write_all(&mut s, &(unlock::MAX_REQUEST as u32 + 1).to_ne_bytes()).unwrap();
            (mode, wrong, early, greet::read_frame::<UnlockResponse>(&mut s).unwrap())
        });
        assert_eq!(mode, 0o666);
        assert_eq!(wrong, UnlockResponse::Failed { retry_in: 60 });
        assert!(matches!(early, UnlockResponse::Wait { retry_in: 59 | 60 }), "{early:?}");
        assert_eq!(oversized, error("invalid request"));
    }

    #[test]
    fn service_accepts_the_right_password() {
        let got = with_service("ok", Duration::ZERO, |path| [call(path, "nope"), call(path, "mojave")]);
        assert_eq!(got, [UnlockResponse::Failed { retry_in: 0 }, UnlockResponse::Success]);
    }
}
