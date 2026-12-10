use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

use mojave_core::greet::{self, ErrorType, GreetRequest, GreetResponse, PowerAction, SOCKET_ENV};
use mojave_core::profile::{PROFILE_DIR, PROFILE_DIR_ENV};
use mojave_core::unlock::SOCKET_ENV as UNLOCK_ENV;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::Options;
use crate::auth::{self, AuthCmd, AuthEvent, AuthHandle, AuthMode};
use crate::profiles::Store;
use crate::unlock::{self, Checker};
use crate::utmp;
use crate::worker::{self, Account, WorkerSpec};
use crate::xauth;
use crate::xserver::XServer;

const DEV_PASSWORD: &str = "mojave";
const SHORT_ROUND: Duration = Duration::from_secs(5);
const SHORT_ROUNDS_BEFORE_BACKOFF: u32 = 3;
const BACKOFF: Duration = Duration::from_secs(30);
const GROUP_GRACE: Duration = Duration::from_secs(3);
const USER_RUNTIME_ROOT: &str = "/var/run/user";
const QUICK_SESSION: Duration = Duration::from_secs(10);
const NOTICE_ENV: &str = "MOJAVE_GREET_NOTICE";
const STYLE_ENV: &str = "MOJAVE_GREET_STYLE";
const SETXKBMAP: &str = "/usr/local/bin/setxkbmap";

fn log(msg: impl std::fmt::Display) {
    eprintln!("mojave-login: {msg}");
}

fn error(description: impl Into<String>) -> GreetResponse {
    GreetResponse::Error { error_type: ErrorType::Error, description: description.into() }
}

enum ConnEvent {
    Request(GreetRequest),
    Invalid,
    Closed,
}

struct Conn {
    id: u64,
    writer: OwnedWriteHalf,
    reader: JoinHandle<()>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

struct Attempt {
    handle: AuthHandle,
    user: String,
    question: bool,
    authenticated: bool,
}

struct Ready {
    handle: AuthHandle,
    user: String,
    cmd: Vec<String>,
    env: Vec<String>,
}

enum Round {
    Shutdown,
    Session(Ready),
    Exited,
}

#[derive(Default)]
struct RoundState {
    conn: Option<Conn>,
    attempt: Option<Attempt>,
    ready: Option<Ready>,
    awaiting: bool,
    deadline: Option<tokio::time::Instant>,
    term_sent: bool,
}

impl RoundState {
    async fn reply(&mut self, resp: GreetResponse) {
        if let Some(c) = &mut self.conn {
            let _ = c.writer.write_all(&greet::encode_frame(&resp)).await;
        }
    }
}

struct Daemon {
    opts: Options,
    shutdown: watch::Receiver<bool>,
    next_conn: u64,
    notice: Option<String>,
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

async fn auth_event(attempt: &mut Option<Attempt>) -> Option<AuthEvent> {
    match attempt {
        Some(a) => a.handle.events.recv().await,
        None => std::future::pending().await,
    }
}

async fn read_conn(id: u64, mut r: OwnedReadHalf, tx: mpsc::Sender<(u64, ConnEvent)>) {
    loop {
        let mut header = [0u8; 4];
        if r.read_exact(&mut header).await.is_err() {
            break;
        }
        let Ok(len) = greet::frame_len(header) else {
            let _ = tx.send((id, ConnEvent::Invalid)).await;
            break;
        };
        let mut payload = vec![0u8; len];
        if r.read_exact(&mut payload).await.is_err() {
            break;
        }
        let ev = match greet::decode_payload(&payload) {
            Ok(req) => ConnEvent::Request(req),
            Err(_) => ConnEvent::Invalid,
        };
        if tx.send((id, ev)).await.is_err() {
            return;
        }
    }
    let _ = tx.send((id, ConnEvent::Closed)).await;
}

async fn terminate_group(pid: u32, child: &mut Child) {
    let pid = pid as libc::pid_t;
    unsafe { libc::kill(-pid, libc::SIGTERM) };
    let deadline = Instant::now() + GROUP_GRACE;
    loop {
        let _ = child.try_wait();
        if unsafe { libc::kill(-pid, 0) } != 0 {
            return;
        }
        if Instant::now() >= deadline {
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn ensure_private_dir(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_dir() && meta.uid() == uid && meta.mode() & 0o7777 == 0o700 {
            return Ok(());
        }
        if meta.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    fs::DirBuilder::new().mode(0o700).create(path)?;
    std::os::unix::fs::chown(path, Some(uid), Some(gid))
}

async fn spawn_worker(spec: &WorkerSpec, kill_on_drop: bool) -> io::Result<Child> {
    let json = serde_json::to_vec(spec).map_err(io::Error::other)?;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--session-worker")
        .stdin(Stdio::piped())
        .kill_on_drop(kill_on_drop)
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| io::Error::other("worker stdin unavailable"))?;
    stdin.write_all(&json).await?;
    drop(stdin);
    Ok(child)
}

async fn power(action: PowerAction) -> GreetResponse {
    let (prog, args): (&str, &[&str]) = match action {
        PowerAction::Suspend => ("/usr/sbin/zzz", &[]),
        PowerAction::Reboot => ("/sbin/shutdown", &["-r", "now"]),
        PowerAction::Poweroff => ("/sbin/shutdown", &["-p", "now"]),
    };
    match Command::new(prog).args(args).stdin(Stdio::null()).output().await {
        Ok(out) if out.status.success() => GreetResponse::Success,
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if msg.is_empty() { error(format!("exit {}", out.status.code().unwrap_or(-1))) } else { error(msg) }
        }
        Err(e) => error(format!("{prog}: {e}")),
    }
}

pub async fn run(opts: Options, shutdown: watch::Receiver<bool>) -> io::Result<()> {
    let mut d = Daemon { opts, shutdown, next_conn: 0, notice: None };
    d.prepare()?;
    if !d.opts.dev
        && let Some(user) = d.opts.config.autologin_user.clone()
    {
        d.autologin(user).await;
    }
    let mut short = 0;
    while !d.stopping() {
        let started = Instant::now();
        match d.greeter_round().await? {
            Round::Shutdown => break,
            Round::Session(ready) => {
                short = 0;
                d.run_session(ready).await;
            }
            Round::Exited => {
                short = if started.elapsed() < SHORT_ROUND { short + 1 } else { 0 };
                if short >= SHORT_ROUNDS_BEFORE_BACKOFF {
                    log("greeter keeps exiting; retrying in 30 s");
                    short = 0;
                    tokio::select! {
                        _ = tokio::time::sleep(BACKOFF) => {}
                        _ = wait_shutdown(&mut d.shutdown) => {}
                    }
                }
            }
        }
    }
    let _ = fs::remove_file(d.socket_path());
    Ok(())
}

impl Daemon {
    fn stopping(&self) -> bool {
        *self.shutdown.borrow() || self.shutdown.has_changed().is_err()
    }

    fn socket_path(&self) -> PathBuf {
        self.opts.run_dir.join("greeter.sock")
    }

    fn display(&self) -> String {
        format!(":{}", self.opts.config.display)
    }

    fn profile_dir(&self) -> PathBuf {
        if self.opts.dev { self.opts.run_dir.join("profiles") } else { PathBuf::from(PROFILE_DIR) }
    }

    fn profile_store(&self) -> Option<Store> {
        let owner = if self.opts.dev {
            None
        } else {
            match worker::account(&self.opts.config.greeter_user) {
                Ok(a) => Some((0, a.gid)),
                Err(e) => {
                    log(format!("login appearance store: greeter user {}: {e}", self.opts.config.greeter_user));
                    return None;
                }
            }
        };
        let store = Store::new(self.profile_dir(), owner);
        match store.prepare() {
            Ok(()) => Some(store),
            Err(e) => {
                log(format!("login appearance store {}: {e}", store.dir().display()));
                None
            }
        }
    }

    fn prepare(&self) -> io::Result<()> {
        let dir = &self.opts.run_dir;
        let mode = if self.opts.dev { 0o700 } else { 0o755 };
        if !self.opts.dev && unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } != 0 {
            log(format!("mlockall: {}", io::Error::last_os_error()));
        }
        fs::DirBuilder::new().recursive(true).mode(mode).create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(mode))?;
        let _ = self.profile_store();
        if self.opts.dev {
            let sessions = dir.join("xsessions");
            fs::create_dir_all(&sessions)?;
            let shell = std::env::current_exe()?.with_file_name("mojave-shell");
            fs::write(
                sessions.join("preview.desktop"),
                format!("[Desktop Entry]\nType=XSession\nName=Mojave preview\nExec={} --preview\n", shell.display()),
            )?;
        }
        Ok(())
    }

    async fn start_x(&self, greeter: Option<&Account>) -> io::Result<(XServer, [u8; 16])> {
        let cfg = &self.opts.config;
        let cookie = xauth::cookie()?;
        let entries = xauth::entries(&xauth::hostname(), cfg.display, &cookie);
        let server_auth = self.opts.run_dir.join("xserver.auth");
        xauth::write_file(&server_auth, &entries, None)?;
        if let Some(a) = greeter {
            xauth::write_file(&self.opts.run_dir.join("greeter.xauth"), &entries, Some((a.uid, a.gid)))?;
        }
        let server = XServer::start(cfg, &server_auth).await?;
        self.apply_keyboard(&server_auth).await;
        Ok((server, cookie))
    }

    async fn apply_keyboard(&self, auth: &Path) {
        let cfg = &self.opts.config;
        let Some(layout) = &cfg.xkb_layout else { return };
        let mut cmd = Command::new(SETXKBMAP);
        cmd.arg("-layout").arg(layout);
        if let Some(variant) = &cfg.xkb_variant {
            cmd.arg("-variant").arg(variant);
        }
        if let Some(options) = &cfg.xkb_options {
            cmd.args(["-option", "", "-option"]).arg(options);
        }
        cmd.env("DISPLAY", self.display()).env("XAUTHORITY", auth).stdin(Stdio::null());
        match cmd.output().await {
            Ok(out) if out.status.success() => {}
            Ok(out) => log(format!("setxkbmap: {}", String::from_utf8_lossy(&out.stderr).trim())),
            Err(e) => log(format!("{SETXKBMAP}: {e}")),
        }
    }

    fn note_quick_exit(&mut self, started: Instant, status: Option<ExitStatus>) {
        let Some(status) = status else { return };
        if started.elapsed() >= QUICK_SESSION {
            return;
        }
        let details = if self.opts.dev { "" } else { " Details are in ~/.local/state/mojave/session.log." };
        self.notice = Some(format!("Your session ended right after it started ({status}).{details}"));
    }

    async fn autologin(&mut self, user: String) {
        let cfg = self.opts.config.clone();
        let mode = AuthMode::NoPassword { service: cfg.pam_service.clone(), tty: self.display() };
        let mut handle = auth::spawn(mode, user.clone(), self.opts.auth_failure_delay);
        let user = loop {
            tokio::select! {
                ev = handle.events.recv() => match ev {
                    Some(AuthEvent::Authenticated(name)) => break name,
                    Some(AuthEvent::Ask(..)) => handle.send(AuthCmd::Answer(None)),
                    Some(AuthEvent::Failed(m)) => {
                        log(format!("autologin for {user} failed: {m}"));
                        self.notice = Some(format!("Automatic login for {user} failed: {m}"));
                        return;
                    }
                    _ => {
                        log(format!("autologin for {user} failed: authentication ended unexpectedly"));
                        self.notice = Some(format!("Automatic login for {user} failed."));
                        return;
                    }
                },
                _ = wait_shutdown(&mut self.shutdown) => return,
            }
        };
        let env = vec!["XDG_SESSION_DESKTOP=mojave".into(), "XDG_CURRENT_DESKTOP=Mojave".into()];
        self.run_session(Ready { handle, user, cmd: cfg.autologin_command, env }).await;
    }

    async fn greeter_round(&mut self) -> io::Result<Round> {
        let dev = self.opts.dev;
        let mut x = None;
        let mut account = None;
        if !dev {
            let acct = match worker::account(&self.opts.config.greeter_user) {
                Ok(a) => a,
                Err(e) => {
                    log(format!("greeter user {}: {e}", self.opts.config.greeter_user));
                    return Ok(Round::Exited);
                }
            };
            match self.start_x(Some(&acct)).await {
                Ok((server, _)) => x = Some(server),
                Err(e) => {
                    log(format!("starting Xorg: {e}"));
                    return Ok(Round::Exited);
                }
            }
            account = Some(acct);
        }

        let sock = self.socket_path();
        let notice = self.notice.take();
        let setup = self.spawn_greeter(&sock, account.as_ref(), notice).await;
        let round = match setup {
            Ok((listener, mut child)) => {
                let round = self.serve(&listener, &mut child).await;
                drop(listener);
                round
            }
            Err(e) => {
                log(format!("starting the greeter: {e}"));
                Round::Exited
            }
        };
        if let Some(server) = x {
            server.stop().await;
        }
        let _ = fs::remove_file(&sock);
        Ok(round)
    }

    async fn spawn_greeter(
        &self,
        sock: &Path,
        account: Option<&Account>,
        notice: Option<String>,
    ) -> io::Result<(UnixListener, Child)> {
        let run_dir = &self.opts.run_dir;
        let _ = fs::remove_file(sock);
        let listener = UnixListener::bind(sock)?;
        fs::set_permissions(sock, fs::Permissions::from_mode(0o600))?;
        let cmd = &self.opts.greeter_cmd;
        let child = match account {
            None => {
                let mut c = Command::new(&cmd[0]);
                c.args(&cmd[1..])
                    .env(SOCKET_ENV, sock)
                    .env("MOJAVE_SESSION_DIRS", run_dir.join("xsessions"))
                    .env("MOJAVE_GREET_STATE", run_dir.join("greeter.toml"))
                    .env(STYLE_ENV, self.opts.config.style.id())
                    .env(PROFILE_DIR_ENV, self.profile_dir())
                    .env_remove(NOTICE_ENV);
                if let Some(n) = &notice {
                    c.env(NOTICE_ENV, n);
                }
                c.stdin(Stdio::null()).process_group(0).kill_on_drop(true).spawn()?
            }
            Some(a) => {
                std::os::unix::fs::chown(sock, Some(a.uid), Some(a.gid))?;
                let runtime = run_dir.join("greeter");
                ensure_private_dir(&runtime, a.uid, a.gid)?;
                let path = |p: &Path| p.display().to_string();
                let mut env = vec![
                    ("DISPLAY".into(), self.display()),
                    ("XAUTHORITY".into(), path(&run_dir.join("greeter.xauth"))),
                    (SOCKET_ENV.into(), path(sock)),
                    ("XDG_RUNTIME_DIR".into(), path(&runtime)),
                    ("HOME".into(), path(&a.home)),
                    (STYLE_ENV.into(), self.opts.config.style.id().into()),
                    (PROFILE_DIR_ENV.into(), path(&self.profile_dir())),
                ];
                if let Some(scale) = self.opts.config.scale() {
                    env.push(("GDK_SCALE".into(), scale.to_string()));
                }
                if let Some(n) = notice {
                    env.push((NOTICE_ENV.into(), n));
                }
                let spec = WorkerSpec {
                    user: a.name.clone(),
                    cmd: cmd.clone(),
                    env,
                    xauth_cookie: None,
                    display: self.opts.config.display,
                    source_profile: false,
                    log_file: Some(".local/state/mojave/greeter.log".into()),
                };
                spawn_worker(&spec, true).await?
            }
        };
        Ok((listener, child))
    }

    async fn serve(&mut self, listener: &UnixListener, child: &mut Child) -> Round {
        let pid = child.id();
        let (tx, mut rx) = mpsc::channel(1);
        let mut st = RoundState::default();
        loop {
            tokio::select! {
                _ = wait_shutdown(&mut self.shutdown) => {
                    if let Some(pid) = pid {
                        terminate_group(pid, child).await;
                    }
                    return Round::Shutdown;
                }
                status = child.wait() => {
                    if let Some(pid) = pid {
                        terminate_group(pid, child).await;
                    }
                    return match st.ready.take() {
                        Some(ready) => Round::Session(ready),
                        None => {
                            match status {
                                Ok(s) => log(format!("greeter exited ({s})")),
                                Err(e) => log(format!("waiting for the greeter: {e}")),
                            }
                            Round::Exited
                        }
                    };
                }
                _ = sleep_until_opt(st.deadline) => {
                    if let Some(pid) = pid {
                        let sig = if st.term_sent { libc::SIGKILL } else { libc::SIGTERM };
                        unsafe { libc::kill(-(pid as libc::pid_t), sig) };
                    }
                    st.deadline = (!st.term_sent).then(|| tokio::time::Instant::now() + GROUP_GRACE);
                    st.term_sent = true;
                }
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) if st.conn.is_some() => {
                        let (_, mut w) = stream.into_split();
                        let busy = greet::encode_frame(&error("another greeter is already connected"));
                        let _ = w.write_all(&busy).await;
                    }
                    Ok((stream, _)) => {
                        self.next_conn += 1;
                        let id = self.next_conn;
                        let (r, writer) = stream.into_split();
                        let reader = tokio::spawn(read_conn(id, r, tx.clone()));
                        st.conn = Some(Conn { id, writer, reader });
                    }
                    Err(e) => log(format!("accepting a greeter connection: {e}")),
                },
                Some((id, ev)) = rx.recv(), if !st.awaiting => {
                    if st.conn.as_ref().map(|c| c.id) != Some(id) {
                        continue;
                    }
                    match ev {
                        ConnEvent::Closed => {
                            st.conn = None;
                            if st.ready.is_none() {
                                st.attempt = None;
                            }
                        }
                        ConnEvent::Invalid => st.reply(error("invalid request")).await,
                        ConnEvent::Request(req) => self.request(&mut st, req).await,
                    }
                }
                ev = auth_event(&mut st.attempt) => {
                    let resp = match ev {
                        Some(AuthEvent::Ask(kind, text)) => {
                            if let Some(a) = &mut st.attempt {
                                a.question = true;
                            }
                            GreetResponse::AuthMessage { auth_message_type: kind, auth_message: text }
                        }
                        Some(AuthEvent::Authenticated(user)) => {
                            if let Some(a) = &mut st.attempt {
                                a.authenticated = true;
                                a.user = user;
                            }
                            GreetResponse::Success
                        }
                        Some(AuthEvent::Failed(msg)) => {
                            st.attempt = None;
                            GreetResponse::Error { error_type: ErrorType::AuthError, description: msg }
                        }
                        _ => {
                            st.attempt = None;
                            error("authentication ended unexpectedly")
                        }
                    };
                    if st.awaiting {
                        st.awaiting = false;
                        st.reply(resp).await;
                    }
                }
            }
        }
    }

    async fn request(&mut self, st: &mut RoundState, req: GreetRequest) {
        let resp = match req {
            GreetRequest::CreateSession { username } => {
                if st.attempt.is_some() || st.ready.is_some() {
                    error("a session is already being configured")
                } else {
                    let mode = if self.opts.dev {
                        AuthMode::Mock { password: DEV_PASSWORD.into() }
                    } else {
                        AuthMode::Pam { service: self.opts.config.pam_service.clone(), tty: self.display() }
                    };
                    let handle = auth::spawn(mode, username.clone(), self.opts.auth_failure_delay);
                    st.attempt = Some(Attempt { handle, user: username, question: false, authenticated: false });
                    st.awaiting = true;
                    return;
                }
            }
            GreetRequest::PostAuthMessageResponse { response } => match &mut st.attempt {
                Some(a) if a.question => {
                    a.question = false;
                    a.handle.send(AuthCmd::Answer(response));
                    st.awaiting = true;
                    return;
                }
                _ => error("no question is pending"),
            },
            GreetRequest::StartSession { cmd, env } => match st.attempt.take() {
                Some(a) if a.authenticated && cmd.is_empty() => {
                    st.attempt = Some(a);
                    error("empty session command")
                }
                Some(a) if a.authenticated => {
                    st.ready = Some(Ready { handle: a.handle, user: a.user, cmd, env });
                    st.deadline = Some(tokio::time::Instant::now() + self.opts.greeter_exit_timeout);
                    GreetResponse::Success
                }
                other => {
                    st.attempt = other;
                    error("not authenticated")
                }
            },
            GreetRequest::CancelSession => {
                st.attempt = None;
                st.ready = None;
                st.deadline = None;
                st.term_sent = false;
                GreetResponse::Success
            }
            GreetRequest::Power { action } => {
                if self.opts.dev {
                    error("power actions are disabled in --dev mode")
                } else {
                    power(action).await
                }
            }
        };
        st.reply(resp).await;
    }

    async fn open(&mut self, ready: &mut Ready) -> Option<Vec<String>> {
        ready.handle.send(AuthCmd::Open);
        loop {
            tokio::select! {
                ev = ready.handle.events.recv() => match ev {
                    Some(AuthEvent::Opened(env)) => return Some(env),
                    Some(AuthEvent::Ask(..)) => ready.handle.send(AuthCmd::Answer(None)),
                    Some(AuthEvent::OpenFailed(m)) => {
                        log(format!("opening session for {} failed: {m}", ready.user));
                        self.notice = Some(format!("Couldn't open your session: {m}"));
                        return None;
                    }
                    _ => {
                        log(format!("opening session for {} failed: authentication ended unexpectedly", ready.user));
                        self.notice = Some("Couldn't open your session.".into());
                        return None;
                    }
                },
                _ = wait_shutdown(&mut self.shutdown) => return None,
            }
        }
    }

    async fn run_session(&mut self, mut ready: Ready) {
        let Some(pam_env) = self.open(&mut ready).await else { return };
        let result = if self.opts.dev {
            self.dev_session(&ready, &pam_env).await
        } else {
            self.real_session(&ready, &pam_env).await
        };
        if let Err(e) = result {
            log(format!("session for {}: {e}", ready.user));
            self.notice = Some(format!("Couldn't start your session: {e}"));
        }
        ready.handle.send(AuthCmd::Close);
    }

    fn unlock_path(&self) -> PathBuf {
        self.opts.run_dir.join("unlock.sock")
    }

    fn unlock_service(&self, uid: u32, user: &str) -> Option<(unlock::Service, (String, String))> {
        let path = self.unlock_path();
        let checker = if self.opts.dev { Checker::Mock(DEV_PASSWORD.into()) } else { Checker::Pam };
        let session = unlock::Session { uid, user: user.to_owned(), tty: self.display() };
        match unlock::Service::bind(&path, session, checker, self.opts.auth_failure_delay, self.profile_store()) {
            Ok(service) => Some((service, (UNLOCK_ENV.to_owned(), path.display().to_string()))),
            Err(e) => {
                log(format!("unlock service {}: {e}; the lock screen falls back to slock", path.display()));
                None
            }
        }
    }

    async fn supervise(&mut self, mut child: Child, unlock: Option<unlock::Service>) -> Option<ExitStatus> {
        let pid = child.id();
        let unlock = async move {
            match unlock {
                Some(service) => service.serve().await,
                None => std::future::pending().await,
            }
        };
        let status = tokio::select! {
            s = child.wait() => s.ok(),
            _ = wait_shutdown(&mut self.shutdown) => None,
            never = unlock => match never {},
        };
        let _ = fs::remove_file(self.unlock_path());
        if let Some(pid) = pid {
            terminate_group(pid, &mut child).await;
        }
        status
    }

    async fn dev_session(&mut self, ready: &Ready, pam_env: &[String]) -> io::Result<()> {
        let (unlock, unlock_env) = self.unlock_service(unsafe { libc::getuid() }, &ready.user).unzip();
        let env = worker::session_env(pam_env, unlock_env.as_slice(), &ready.env);
        let child = Command::new(&ready.cmd[0])
            .args(&ready.cmd[1..])
            .envs(env)
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()?;
        let started = Instant::now();
        let status = self.supervise(child, unlock).await;
        self.note_quick_exit(started, status);
        Ok(())
    }

    async fn real_session(&mut self, ready: &Ready, pam_env: &[String]) -> io::Result<()> {
        let account = worker::account(&ready.user)?;
        let (server, cookie) = self.start_x(None).await?;
        let runtime = PathBuf::from(USER_RUNTIME_ROOT).join(account.uid.to_string());
        let result = self.user_session(ready, pam_env, &account, &runtime, &cookie).await;
        server.stop().await;
        let _ = fs::remove_dir_all(&runtime);
        result
    }

    async fn user_session(
        &mut self,
        ready: &Ready,
        pam_env: &[String],
        account: &Account,
        runtime: &Path,
        cookie: &[u8; 16],
    ) -> io::Result<()> {
        let root = Path::new(USER_RUNTIME_ROOT);
        if !root.is_dir() {
            fs::DirBuilder::new().recursive(true).mode(0o755).create(root)?;
        }
        let _ = fs::remove_dir_all(runtime);
        ensure_private_dir(runtime, account.uid, account.gid)?;
        let display = self.display();
        let mut base = vec![
            ("HOME".to_owned(), account.home.display().to_string()),
            ("USER".to_owned(), account.name.clone()),
            ("LOGNAME".to_owned(), account.name.clone()),
            ("SHELL".to_owned(), account.shell.clone()),
            ("DISPLAY".to_owned(), display.clone()),
            ("XDG_RUNTIME_DIR".to_owned(), runtime.display().to_string()),
            ("XDG_SESSION_TYPE".to_owned(), "x11".to_owned()),
            ("XDG_SESSION_CLASS".to_owned(), "user".to_owned()),
        ];
        if let Some(scale) = self.opts.config.scale() {
            base.push(("GDK_SCALE".to_owned(), scale.to_string()));
        }
        let (unlock, unlock_env) = self.unlock_service(account.uid, &account.name).unzip();
        base.extend(unlock_env);
        let spec = WorkerSpec {
            user: account.name.clone(),
            cmd: ready.cmd.clone(),
            env: worker::session_env(pam_env, &base, &ready.env),
            xauth_cookie: Some(xauth::to_hex(cookie)),
            display: self.opts.config.display,
            source_profile: true,
            log_file: Some(".local/state/mojave/session.log".into()),
        };
        let child = spawn_worker(&spec, false).await?;
        let pid = child.id().map_or(0, |p| p as i32);
        utmp::login(&account.name, &display, pid);
        let started = Instant::now();
        let status = self.supervise(child, unlock).await;
        self.note_quick_exit(started, status);
        utmp::logout(&display, pid);
        Ok(())
    }
}
