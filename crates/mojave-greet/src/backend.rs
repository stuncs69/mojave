use std::cell::RefCell;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk::{gio, glib};
use mojave_core::greet::{AuthMessageType, ErrorType, GreetRequest, GreetResponse, read_frame, write_frame};

pub type Reply = Box<dyn FnOnce(io::Result<GreetResponse>)>;

pub trait Backend {
    fn send(&self, req: GreetRequest, reply: Reply);
}

pub struct GreetdBackend {
    stream: Arc<Mutex<UnixStream>>,
}

impl GreetdBackend {
    pub fn connect(path: &Path) -> io::Result<Self> {
        Ok(GreetdBackend { stream: Arc::new(Mutex::new(UnixStream::connect(path)?)) })
    }
}

impl Backend for GreetdBackend {
    fn send(&self, req: GreetRequest, reply: Reply) {
        let stream = self.stream.clone();
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || {
                let mut s = stream.lock().unwrap_or_else(|e| e.into_inner());
                write_frame(&mut *s, &req)?;
                read_frame(&mut *s)
            })
            .await
            .unwrap_or_else(|_| Err(io::Error::other("greeter backend thread panicked")));
            reply(res);
        });
    }
}

pub struct MockBackend {
    users: Vec<String>,
    password: String,
    state: RefCell<(Option<String>, bool)>,
}

impl MockBackend {
    pub fn new(users: Vec<String>, password: &str) -> Self {
        MockBackend { users, password: password.into(), state: RefCell::new((None, false)) }
    }

    fn error(description: &str) -> GreetResponse {
        GreetResponse::Error { error_type: ErrorType::Error, description: description.into() }
    }

    fn handle(&self, req: GreetRequest) -> (GreetResponse, bool) {
        let mut state = self.state.borrow_mut();
        match req {
            GreetRequest::CreateSession { username } => {
                *state = (Some(username), false);
                let msg = GreetResponse::AuthMessage {
                    auth_message_type: AuthMessageType::Secret,
                    auth_message: "Password:".into(),
                };
                (msg, false)
            }
            GreetRequest::PostAuthMessageResponse { response } => {
                let Some(user) = state.0.clone() else { return (Self::error("No login in progress"), false) };
                if self.users.contains(&user) && response.as_deref() == Some(self.password.as_str()) {
                    state.1 = true;
                    (GreetResponse::Success, false)
                } else {
                    *state = (None, false);
                    let msg = GreetResponse::Error {
                        error_type: ErrorType::AuthError,
                        description: "Login incorrect".into(),
                    };
                    (msg, true)
                }
            }
            GreetRequest::StartSession { cmd, .. } => {
                if !state.1 {
                    return (Self::error("No login in progress"), false);
                }
                if cmd.is_empty() {
                    return (Self::error("No session command"), false);
                }
                *state = (None, false);
                (GreetResponse::Success, false)
            }
            GreetRequest::CancelSession => {
                *state = (None, false);
                (GreetResponse::Success, false)
            }
            GreetRequest::Power { .. } => (Self::error("Power actions do nothing in the preview."), false),
        }
    }
}

impl Backend for MockBackend {
    fn send(&self, req: GreetRequest, reply: Reply) {
        let (resp, delayed) = self.handle(req);
        if delayed {
            glib::timeout_add_local_once(Duration::from_millis(600), move || reply(Ok(resp)));
        } else {
            glib::idle_add_local_once(move || reply(Ok(resp)));
        }
    }
}
