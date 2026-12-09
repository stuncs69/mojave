use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use mojave_core::greet::AuthMessageType;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::pam::{Conversation, Pam};
use crate::worker;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthEvent {
    Ask(AuthMessageType, String),
    Authenticated(String),
    Failed(String),
    Opened(Vec<String>),
    OpenFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthCmd {
    Answer(Option<String>),
    Open,
    Close,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthMode {
    Pam { service: String, tty: String },
    Mock { password: String },
    NoPassword { service: String, tty: String },
}

pub struct AuthHandle {
    pub events: UnboundedReceiver<AuthEvent>,
    cmds: mpsc::Sender<AuthCmd>,
    join: Option<thread::JoinHandle<()>>,
}

impl AuthHandle {
    pub fn send(&self, cmd: AuthCmd) {
        let _ = self.cmds.send(cmd);
    }
}

impl Drop for AuthHandle {
    fn drop(&mut self) {
        let _ = self.cmds.send(AuthCmd::Cancel);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct Link {
    events: UnboundedSender<AuthEvent>,
    cmds: mpsc::Receiver<AuthCmd>,
    cancelled: Cell<bool>,
}

impl Link {
    fn send(&self, ev: AuthEvent) {
        let _ = self.events.send(ev);
    }

    fn answer(&self) -> Option<String> {
        if self.cancelled.get() {
            return None;
        }
        loop {
            match self.cmds.recv() {
                Ok(AuthCmd::Answer(a)) => return a,
                Ok(AuthCmd::Open | AuthCmd::Close) => continue,
                Ok(AuthCmd::Cancel) | Err(_) => {
                    self.cancelled.set(true);
                    return None;
                }
            }
        }
    }

    fn next(&self) -> Option<AuthCmd> {
        if self.cancelled.get() {
            return None;
        }
        loop {
            match self.cmds.recv() {
                Ok(AuthCmd::Answer(_)) => continue,
                Ok(AuthCmd::Cancel) | Err(_) => {
                    self.cancelled.set(true);
                    return None;
                }
                Ok(cmd) => return Some(cmd),
            }
        }
    }

    fn fail(&self, delay: Duration, msg: String) {
        if self.cancelled.get() {
            return;
        }
        thread::sleep(delay);
        self.send(AuthEvent::Failed(msg));
    }
}

struct Asker(Rc<Link>);

impl Conversation for Asker {
    fn ask(&mut self, kind: AuthMessageType, text: &str) -> Option<String> {
        if self.0.cancelled.get() {
            return None;
        }
        self.0.send(AuthEvent::Ask(kind, text.to_owned()));
        self.0.answer()
    }
}

fn wipe(s: Option<String>) {
    if let Some(mut s) = s {
        unsafe { s.as_bytes_mut() }.fill(0);
    }
}

pub fn spawn(mode: AuthMode, user: String, failure_delay: Duration) -> AuthHandle {
    let (ev_tx, ev_rx) = unbounded_channel();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let join = thread::spawn(move || {
        let link = Rc::new(Link { events: ev_tx, cmds: cmd_rx, cancelled: Cell::new(false) });
        match mode {
            AuthMode::Mock { password } => run_mock(&link, &user, &password, failure_delay),
            AuthMode::Pam { service, tty } => run_pam(&link, &service, &user, &tty, true, failure_delay),
            AuthMode::NoPassword { service, tty } => run_pam(&link, &service, &user, &tty, false, failure_delay),
        }
    });
    AuthHandle { events: ev_rx, cmds: cmd_tx, join: Some(join) }
}

fn run_mock(link: &Rc<Link>, user: &str, password: &str, delay: Duration) {
    let answer = Asker(link.clone()).ask(AuthMessageType::Secret, "Password:");
    let me = std::env::var("USER").ok();
    let ok = answer.as_deref() == Some(password) && me.as_deref() == Some(user);
    wipe(answer);
    if !ok {
        link.fail(delay, "Login incorrect".into());
        return;
    }
    link.send(AuthEvent::Authenticated(user.to_owned()));
    if link.next() != Some(AuthCmd::Open) {
        return;
    }
    link.send(AuthEvent::Opened(Vec::new()));
    while link.next().is_some_and(|c| c != AuthCmd::Close) {}
}

fn run_pam(link: &Rc<Link>, service: &str, user: &str, tty: &str, authenticate: bool, delay: Duration) {
    let mut pam = match Pam::start(service, user, Box::new(Asker(link.clone()))) {
        Ok(p) => p,
        Err(e) => return link.fail(delay, e),
    };
    if let Err(e) = pam.set_tty(tty) {
        return link.fail(delay, e);
    }
    if authenticate && pam.authenticate().is_err() {
        return link.fail(delay, "Login incorrect".into());
    }
    if let Err(e) = pam.account() {
        return link.fail(delay, e);
    }
    let user = match pam.user() {
        Ok(user) => user,
        Err(e) => return link.fail(delay, e),
    };
    if !worker::account(&user).is_ok_and(|a| worker::login_shell(&a.shell)) {
        return link.fail(delay, "This account is currently not available.".into());
    }
    link.send(AuthEvent::Authenticated(user));
    if link.next() != Some(AuthCmd::Open) {
        return;
    }
    match pam.open_session() {
        Ok(env) => link.send(AuthEvent::Opened(env)),
        Err(e) => return link.send(AuthEvent::OpenFailed(e)),
    }
    while link.next().is_some_and(|c| c != AuthCmd::Close) {}
    pam.close_session();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> String {
        std::env::var("USER").unwrap_or_default()
    }

    #[test]
    fn mock_accepts_the_password_and_opens() {
        let mut h = spawn(AuthMode::Mock { password: "mojave".into() }, user(), Duration::ZERO);
        assert_eq!(h.events.blocking_recv(), Some(AuthEvent::Ask(AuthMessageType::Secret, "Password:".into())));
        h.send(AuthCmd::Answer(Some("mojave".into())));
        assert_eq!(h.events.blocking_recv(), Some(AuthEvent::Authenticated(user())));
        h.send(AuthCmd::Open);
        assert_eq!(h.events.blocking_recv(), Some(AuthEvent::Opened(Vec::new())));
        h.send(AuthCmd::Close);
        assert_eq!(h.events.blocking_recv(), None);
    }

    #[test]
    fn mock_rejects_wrong_password_and_cancel_unblocks() {
        let mut h = spawn(AuthMode::Mock { password: "mojave".into() }, user(), Duration::ZERO);
        h.events.blocking_recv();
        h.send(AuthCmd::Answer(Some("wrong".into())));
        assert_eq!(h.events.blocking_recv(), Some(AuthEvent::Failed("Login incorrect".into())));

        let mut h = spawn(AuthMode::Mock { password: "mojave".into() }, user(), Duration::ZERO);
        h.events.blocking_recv();
        drop(h);
    }
}
