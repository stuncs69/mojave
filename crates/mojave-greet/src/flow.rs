use std::io;

use mojave_core::greet::{AuthMessageType, ErrorType, GreetRequest, GreetResponse};

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Send(GreetRequest),
    ShowPrompt { secret: bool, text: String },
    Message { text: String, error: bool },
    ClearInput,
    Rejected,
    Busy(bool),
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Authenticating,
    Prompt,
    Launching,
}

pub struct Flow {
    state: State,
    pending_password: Option<String>,
    cmd: Vec<String>,
    env: Vec<String>,
    epoch: u64,
}

const WRONG_PASSWORD: &str = "Login incorrect. Check the password and try again.";

fn wipe(secret: Option<String>) {
    if let Some(mut s) = secret {
        unsafe { s.as_bytes_mut() }.fill(0);
    }
}

impl Default for Flow {
    fn default() -> Self {
        Flow { state: State::Idle, pending_password: None, cmd: Vec::new(), env: Vec::new(), epoch: 0 }
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        wipe(self.pending_password.take());
    }
}

impl Flow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    fn reset(&mut self) {
        wipe(self.pending_password.take());
        self.cmd.clear();
        self.env.clear();
        self.state = State::Idle;
        self.epoch += 1;
    }

    pub fn submit(&mut self, user: &str, password: String, cmd: Vec<String>, env: Vec<String>) -> Vec<Effect> {
        if self.state != State::Idle {
            wipe(Some(password));
            return Vec::new();
        }
        self.pending_password = Some(password);
        self.cmd = cmd;
        self.env = env;
        self.state = State::Authenticating;
        vec![Effect::Busy(true), Effect::Send(GreetRequest::CreateSession { username: user.into() })]
    }

    pub fn answer(&mut self, text: String) -> Vec<Effect> {
        if self.state != State::Prompt {
            wipe(Some(text));
            return Vec::new();
        }
        self.state = State::Authenticating;
        vec![
            Effect::Busy(true),
            Effect::ClearInput,
            Effect::Send(GreetRequest::PostAuthMessageResponse { response: Some(text) }),
        ]
    }

    pub fn on_response(&mut self, r: io::Result<GreetResponse>) -> Vec<Effect> {
        if self.state == State::Idle {
            return Vec::new();
        }
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                self.reset();
                return vec![
                    Effect::Busy(false),
                    Effect::Message { text: format!("Login service unavailable: {e}"), error: true },
                ];
            }
        };
        match r {
            GreetResponse::AuthMessage { auth_message_type, auth_message } => match auth_message_type {
                AuthMessageType::Secret => match self.pending_password.take() {
                    Some(pw) => {
                        vec![Effect::Send(GreetRequest::PostAuthMessageResponse { response: Some(pw) })]
                    }
                    None => {
                        self.state = State::Prompt;
                        vec![Effect::Busy(false), Effect::ShowPrompt { secret: true, text: auth_message }]
                    }
                },
                AuthMessageType::Visible => {
                    self.state = State::Prompt;
                    vec![Effect::Busy(false), Effect::ShowPrompt { secret: false, text: auth_message }]
                }
                AuthMessageType::Info | AuthMessageType::Error => vec![
                    Effect::Message { text: auth_message, error: auth_message_type == AuthMessageType::Error },
                    Effect::Send(GreetRequest::PostAuthMessageResponse { response: None }),
                ],
            },
            GreetResponse::Success if self.state != State::Launching => {
                self.state = State::Launching;
                let cmd = std::mem::take(&mut self.cmd);
                let env = std::mem::take(&mut self.env);
                vec![Effect::Send(GreetRequest::StartSession { cmd, env })]
            }
            GreetResponse::Success => {
                self.reset();
                vec![Effect::Busy(false), Effect::Done]
            }
            GreetResponse::Error { error_type: ErrorType::AuthError, .. } => {
                self.reset();
                vec![
                    Effect::Busy(false),
                    Effect::ClearInput,
                    Effect::Rejected,
                    Effect::Message { text: WRONG_PASSWORD.into(), error: true },
                ]
            }
            GreetResponse::Error { error_type: ErrorType::Error, description } => {
                self.reset();
                vec![Effect::Busy(false), Effect::Message { text: description, error: true }]
            }
        }
    }

    pub fn cancel(&mut self) -> Vec<Effect> {
        if self.state == State::Idle {
            return Vec::new();
        }
        self.reset();
        vec![
            Effect::Send(GreetRequest::CancelSession),
            Effect::Busy(false),
            Effect::ClearInput,
            Effect::Message { text: String::new(), error: false },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(text: &str) -> io::Result<GreetResponse> {
        Ok(GreetResponse::AuthMessage { auth_message_type: AuthMessageType::Secret, auth_message: text.into() })
    }

    fn start(flow: &mut Flow) -> Vec<Effect> {
        flow.submit(
            "tim",
            "pw".into(),
            vec!["/bin/sh".into(), "-c".into(), "mojave-session".into()],
            vec!["XDG_SESSION_DESKTOP=mojave".into()],
        )
    }

    #[test]
    fn success_path_starts_the_session() {
        let mut flow = Flow::new();
        let fx = start(&mut flow);
        assert_eq!(fx[1], Effect::Send(GreetRequest::CreateSession { username: "tim".into() }));
        assert_eq!(
            flow.on_response(secret("Password:")),
            [Effect::Send(GreetRequest::PostAuthMessageResponse { response: Some("pw".into()) })]
        );
        assert_eq!(
            flow.on_response(Ok(GreetResponse::Success)),
            [Effect::Send(GreetRequest::StartSession {
                cmd: vec!["/bin/sh".into(), "-c".into(), "mojave-session".into()],
                env: vec!["XDG_SESSION_DESKTOP=mojave".into()],
            })]
        );
        assert_eq!(flow.on_response(Ok(GreetResponse::Success)), [Effect::Busy(false), Effect::Done]);
        assert!(flow.is_idle());
    }

    #[test]
    fn wrong_password_resets_with_message() {
        let mut flow = Flow::new();
        start(&mut flow);
        flow.on_response(secret("Password:"));
        let fx = flow.on_response(Ok(GreetResponse::Error {
            error_type: ErrorType::AuthError,
            description: "Login incorrect".into(),
        }));
        assert_eq!(
            fx,
            [
                Effect::Busy(false),
                Effect::ClearInput,
                Effect::Rejected,
                Effect::Message { text: WRONG_PASSWORD.into(), error: true }
            ]
        );
        assert!(flow.is_idle());
    }

    #[test]
    fn info_messages_continue_automatically() {
        let mut flow = Flow::new();
        start(&mut flow);
        let fx = flow.on_response(Ok(GreetResponse::AuthMessage {
            auth_message_type: AuthMessageType::Info,
            auth_message: "Welcome".into(),
        }));
        assert_eq!(
            fx,
            [
                Effect::Message { text: "Welcome".into(), error: false },
                Effect::Send(GreetRequest::PostAuthMessageResponse { response: None }),
            ]
        );
    }

    #[test]
    fn second_secret_prompts_the_user() {
        let mut flow = Flow::new();
        start(&mut flow);
        flow.on_response(secret("Password:"));
        let fx = flow.on_response(secret("One-time code:"));
        assert_eq!(fx, [Effect::Busy(false), Effect::ShowPrompt { secret: true, text: "One-time code:".into() }]);
        assert_eq!(
            flow.answer("123456".into()),
            [
                Effect::Busy(true),
                Effect::ClearInput,
                Effect::Send(GreetRequest::PostAuthMessageResponse { response: Some("123456".into()) }),
            ]
        );
    }

    #[test]
    fn transport_error_resets() {
        let mut flow = Flow::new();
        start(&mut flow);
        let fx = flow.on_response(Err(io::Error::other("broken pipe")));
        assert_eq!(
            fx,
            [
                Effect::Busy(false),
                Effect::Message { text: "Login service unavailable: broken pipe".into(), error: true }
            ]
        );
        assert!(flow.is_idle());
        assert!(flow.on_response(Ok(GreetResponse::Success)).is_empty());
    }

    #[test]
    fn cancel_sends_cancel_session() {
        let mut flow = Flow::new();
        assert!(flow.cancel().is_empty());
        start(&mut flow);
        let epoch = flow.epoch();
        let fx = flow.cancel();
        assert_eq!(fx[0], Effect::Send(GreetRequest::CancelSession));
        assert!(flow.is_idle());
        assert_ne!(flow.epoch(), epoch);
    }
}
