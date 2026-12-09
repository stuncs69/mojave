use serde::{Deserialize, Serialize};

use crate::config::Action;
use crate::notify::{NewNotification, Notification};
use crate::phase::{AppearanceMode, Phase, PhaseState, Sun};
use crate::system::{SystemSample, WorkspaceInfo};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Status,
    Appearance,
    SetMode { mode: AppearanceMode },
    SetTimeScale { scale: f64 },
    Notify(NewNotification),
    Notifications,
    Dismiss { id: u32 },
    ClearNotifications,
    SetDoNotDisturb { enabled: bool },
    GetConfig { key: Option<String> },
    SetConfig { key: String, value: String },
    ReloadConfig,
    System,
    Workspaces,
    FocusWorkspace { index: u32 },
    Action(Action),
    Subscribe { topics: Vec<Topic> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Appearance,
    Notifications,
    Config,
    Workspaces,
    System,
    Actions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceInfo {
    pub mode: AppearanceMode,
    pub state: PhaseState,
    pub sun: Sun,
    pub minute: f64,
    pub time_scale: f64,
    pub next: Option<(Phase, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusInfo {
    pub version: String,
    pub pid: u32,
    pub uptime_secs: u64,
    pub platform: String,
    pub config_path: String,
    pub subscribers: u32,
    pub notifications: u32,
    pub do_not_disturb: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error { message: String },
    Pong { version: u32 },
    Status(StatusInfo),
    Appearance(AppearanceInfo),
    Notified { id: u32 },
    Notifications(Vec<Notification>),
    Config { value: String },
    System(SystemSample),
    Workspaces(Vec<WorkspaceInfo>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Event {
    Appearance(AppearanceInfo),
    Notification { notification: Notification, popup: bool },
    NotificationClosed { id: u32 },
    NotificationsCleared,
    DoNotDisturb { enabled: bool },
    ConfigChanged,
    Workspaces(Vec<WorkspaceInfo>),
    System(SystemSample),
    Action(Action),
}

impl Event {
    pub fn topic(&self) -> Topic {
        match self {
            Event::Appearance(_) => Topic::Appearance,
            Event::Notification { .. }
            | Event::NotificationClosed { .. }
            | Event::NotificationsCleared
            | Event::DoNotDisturb { .. } => Topic::Notifications,
            Event::ConfigChanged => Topic::Config,
            Event::Workspaces(_) => Topic::Workspaces,
            Event::System(_) => Topic::System,
            Event::Action(_) => Topic::Actions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    pub id: u64,
    pub request: Request,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Reply { id: u64, response: Response },
    Event { event: Event },
}

pub fn encode<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types serialize");
    s.push('\n');
    s
}

#[cfg(unix)]
pub use client::Client;

#[cfg(unix)]
mod client {
    use std::fs;
    use std::io::{self, BufRead, BufReader, Write};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::Duration;

    use super::*;

    pub struct Client {
        reader: BufReader<UnixStream>,
        writer: UnixStream,
        next_id: u64,
    }

    fn verify_private(path: &Path) -> io::Result<()> {
        let uid = unsafe { libc::getuid() };
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let (dir, socket) = (fs::symlink_metadata(dir)?, fs::symlink_metadata(path)?);
        if dir.uid() != uid || dir.mode() & 0o022 != 0 || socket.uid() != uid {
            let msg = format!("{} is not private to this user", path.display());
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, msg));
        }
        Ok(())
    }

    fn invalid(e: impl std::fmt::Display) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, e.to_string())
    }

    impl Client {
        pub fn connect() -> io::Result<Self> {
            Self::connect_to(&crate::paths::socket_path())
        }

        pub fn connect_to(path: &Path) -> io::Result<Self> {
            verify_private(path)?;
            let stream = UnixStream::connect(path)?;
            Ok(Self { reader: BufReader::new(stream.try_clone()?), writer: stream, next_id: 1 })
        }

        pub fn set_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
            self.writer.set_read_timeout(timeout)
        }

        pub fn call(&mut self, request: Request) -> io::Result<Response> {
            let id = self.next_id;
            self.next_id += 1;
            self.writer.write_all(encode(&ClientMessage { id, request }).as_bytes())?;
            loop {
                if let ServerMessage::Reply { id: rid, response } = self.read()?
                    && rid == id
                {
                    return Ok(response);
                }
            }
        }

        pub fn next_event(&mut self) -> io::Result<Event> {
            loop {
                if let ServerMessage::Event { event } = self.read()? {
                    return Ok(event);
                }
            }
        }

        fn read(&mut self) -> io::Result<ServerMessage> {
            let mut line = String::new();
            if self.reader.read_line(&mut line)? == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "mojaved closed the connection"));
            }
            serde_json::from_str(&line).map_err(invalid)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        let msg = ClientMessage { id: 3, request: Request::SetMode { mode: AppearanceMode::Fixed(Phase::Dusk) } };
        assert_eq!(encode(&msg), "{\"id\":3,\"request\":{\"method\":\"set_mode\",\"params\":{\"mode\":\"dusk\"}}}\n");
        let ping = encode(&ClientMessage { id: 1, request: Request::Ping });
        assert_eq!(ping, "{\"id\":1,\"request\":{\"method\":\"ping\"}}\n");
    }

    #[test]
    fn server_messages_disambiguate() {
        let reply = encode(&ServerMessage::Reply { id: 9, response: Response::Notified { id: 4 } });
        let event = encode(&ServerMessage::Event { event: Event::DoNotDisturb { enabled: true } });
        assert!(matches!(serde_json::from_str(&reply).unwrap(), ServerMessage::Reply { id: 9, .. }));
        assert!(matches!(
            serde_json::from_str(&event).unwrap(),
            ServerMessage::Event { event: Event::DoNotDisturb { enabled: true } }
        ));
        let action = encode(&ClientMessage { id: 2, request: Request::Action(Action::Workspace(3)) });
        let back: ClientMessage = serde_json::from_str(&action).unwrap();
        assert_eq!(back.request, Request::Action(Action::Workspace(3)));
    }
}
