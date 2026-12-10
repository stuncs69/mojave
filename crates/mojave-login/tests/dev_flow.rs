use std::fs;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use mojave_core::greet::{
    AuthMessageType, ErrorType, GreetRequest, GreetResponse, PowerAction, read_frame, write_frame,
};
use mojave_core::unlock::{self, UnlockResponse};
use mojave_login::{LoginConfig, Options};
use tokio::sync::watch;

const WAIT: Duration = Duration::from_secs(5);

fn call(stream: &mut UnixStream, req: GreetRequest) -> GreetResponse {
    write_frame(stream, &req).unwrap();
    read_frame(stream).unwrap()
}

fn connect(sock: &Path) -> UnixStream {
    let start = Instant::now();
    loop {
        match UnixStream::connect(sock) {
            Ok(s) => {
                s.set_read_timeout(Some(WAIT)).unwrap();
                return s;
            }
            Err(e) if start.elapsed() > WAIT => panic!("connecting to {}: {e}", sock.display()),
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn secret() -> GreetResponse {
    GreetResponse::AuthMessage { auth_message_type: AuthMessageType::Secret, auth_message: "Password:".into() }
}

fn error(error_type: ErrorType, description: &str) -> GreetResponse {
    GreetResponse::Error { error_type, description: description.into() }
}

fn answer(text: &str) -> GreetRequest {
    GreetRequest::PostAuthMessageResponse { response: Some(text.into()) }
}

struct Running {
    stop: watch::Sender<bool>,
    done: mpsc::Receiver<io::Result<()>>,
    thread: thread::JoinHandle<()>,
}

fn start(run_dir: &Path, greeter: String) -> Running {
    let opts = Options {
        dev: true,
        config: LoginConfig::default(),
        run_dir: run_dir.to_owned(),
        auth_failure_delay: Duration::ZERO,
        greeter_exit_timeout: Duration::from_millis(100),
        greeter_cmd: vec!["/bin/sh".into(), "-c".into(), greeter],
    };
    let (stop, shutdown) = watch::channel(false);
    let (done_tx, done) = mpsc::channel::<io::Result<()>>();
    let thread = thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let local = tokio::task::LocalSet::new();
        let result = local.block_on(&rt, mojave_login::run(opts, shutdown));
        let _ = done_tx.send(result);
    });
    Running { stop, done, thread }
}

impl Running {
    fn stop(self) {
        self.stop.send(true).unwrap();
        let result = self.done.recv_timeout(WAIT).expect("run returns after shutdown");
        assert!(result.is_ok(), "{result:?}");
        self.thread.join().unwrap();
    }
}

fn written(path: &Path) -> String {
    let started = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(started.elapsed() < WAIT, "session did not write {}", path.display());
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn dev_login_runs_a_session_and_returns_to_the_greeter() {
    let user = std::env::var("USER").expect("USER is set");
    let home = std::env::var("HOME").expect("HOME is set");
    let run_dir: PathBuf = std::env::temp_dir().join(format!("mojave-login-test-{}", std::process::id()));
    let sock = run_dir.join("greeter.sock");
    let out = run_dir.join("out");
    let notices = run_dir.join("notices");
    let greeter =
        format!("printf '%s\\n' \"${{MOJAVE_GREET_NOTICE:-none}}\" >> '{}'; exec sleep 600", notices.display());
    let daemon = start(&run_dir, greeter);
    let mut greeter = connect(&sock);
    assert_eq!(call(&mut greeter, GreetRequest::CreateSession { username: user.clone() }), secret());
    assert_eq!(call(&mut greeter, answer("wrong")), error(ErrorType::AuthError, "Login incorrect"));
    assert_eq!(call(&mut greeter, GreetRequest::CreateSession { username: user.clone() }), secret());
    assert_eq!(call(&mut greeter, answer("mojave")), GreetResponse::Success);

    let mut second = connect(&sock);
    let busy: GreetResponse = read_frame(&mut second).unwrap();
    assert_eq!(busy, error(ErrorType::Error, "another greeter is already connected"));

    assert_eq!(
        call(&mut greeter, GreetRequest::Power { action: PowerAction::Reboot }),
        error(ErrorType::Error, "power actions are disabled in --dev mode")
    );
    let start = GreetRequest::StartSession {
        cmd: vec!["/bin/sh".into(), "-c".into(), "printf %s \"$HOME\" > \"$MJ_OUT\"".into()],
        env: vec![format!("MJ_OUT={}", out.display()), "HOME=/nonexistent".into()],
    };
    assert_eq!(call(&mut greeter, start), GreetResponse::Success);

    assert_eq!(written(&out), home);

    let started = Instant::now();
    let mut next = loop {
        let mut s = connect(&sock);
        if let Ok(()) = write_frame(&mut s, &GreetRequest::CreateSession { username: user.clone() })
            && let Ok(resp) = read_frame::<GreetResponse>(&mut s)
        {
            assert_eq!(resp, secret());
            break s;
        }
        assert!(started.elapsed() < WAIT, "no new greeter round");
        thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(call(&mut next, GreetRequest::CancelSession), GreetResponse::Success);
    let seen = fs::read_to_string(&notices).unwrap();
    let rounds: Vec<&str> = seen.lines().collect();
    assert_eq!(rounds.len(), 2, "{seen}");
    assert_eq!(rounds[0], "none");
    assert!(rounds[1].starts_with("Your session ended right after it started"), "{seen}");

    daemon.stop();
    assert!(!sock.exists());
    fs::remove_dir_all(&run_dir).unwrap();
}

#[test]
fn a_dev_session_gets_the_lock_screen_password_check() {
    let user = std::env::var("USER").expect("USER is set");
    let run_dir: PathBuf = std::env::temp_dir().join(format!("mojave-login-unlock-test-{}", std::process::id()));
    let out = run_dir.join("out");
    let daemon = start(&run_dir, "exec sleep 600".into());

    let mut greeter = connect(&run_dir.join("greeter.sock"));
    assert_eq!(call(&mut greeter, GreetRequest::CreateSession { username: user }), secret());
    assert_eq!(call(&mut greeter, answer("mojave")), GreetResponse::Success);
    let start = GreetRequest::StartSession {
        cmd: vec![
            "/bin/sh".into(),
            "-c".into(),
            "printf %s \"$MOJAVE_UNLOCK_SOCK\" > \"$MJ_OUT\"; exec sleep 600".into(),
        ],
        env: vec![format!("MJ_OUT={}", out.display()), format!("{}=/tmp/not-mojave-login", unlock::SOCKET_ENV)],
    };
    assert_eq!(call(&mut greeter, start), GreetResponse::Success);

    let path = PathBuf::from(written(&out));
    assert_eq!(path, run_dir.join("unlock.sock"), "the greeter must not choose the socket");
    let check = |password: &str| unlock::verify(&path, password.into(), WAIT).unwrap();
    assert_eq!(check("wrong"), UnlockResponse::Failed { retry_in: 0 });
    assert_eq!(check("mojave"), UnlockResponse::Success);

    daemon.stop();
    assert!(!path.exists());
    fs::remove_dir_all(&run_dir).unwrap();
}
