use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const SOCKET_ENV: &str = "GREETD_SOCK";
pub const MAX_FRAME: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GreetRequest {
    CreateSession {
        username: String,
    },
    PostAuthMessageResponse {
        response: Option<String>,
    },
    StartSession {
        cmd: Vec<String>,
        #[serde(default)]
        env: Vec<String>,
    },
    CancelSession,
    Power {
        action: PowerAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Suspend,
    Reboot,
    Poweroff,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GreetResponse {
    Success,
    Error { error_type: ErrorType, description: String },
    AuthMessage { auth_message_type: AuthMessageType, auth_message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorType {
    Error,
    AuthError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMessageType {
    Visible,
    Secret,
    Info,
    Error,
}

pub fn encode_frame<T: Serialize>(msg: &T) -> Vec<u8> {
    let body = serde_json::to_vec(msg).expect("greet messages always serialize");
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_ne_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn frame_len(header: [u8; 4]) -> io::Result<usize> {
    let len = u32::from_ne_bytes(header) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "greet frame too large"));
    }
    Ok(len)
}

pub fn decode_payload<T: DeserializeOwned>(payload: &[u8]) -> io::Result<T> {
    serde_json::from_slice(payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn read_frame<T: DeserializeOwned>(r: &mut impl Read) -> io::Result<T> {
    let mut header = [0u8; 4];
    r.read_exact(&mut header)?;
    let mut payload = vec![0u8; frame_len(header)?];
    r.read_exact(&mut payload)?;
    decode_payload(&payload)
}

pub fn write_frame<T: Serialize>(w: &mut impl Write, msg: &T) -> io::Result<()> {
    w.write_all(&encode_frame(msg))?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn encodes_native_length_and_compact_json() {
        let json = r#"{"type":"create_session","username":"me"}"#;
        let mut expected = (json.len() as u32).to_ne_bytes().to_vec();
        expected.extend_from_slice(json.as_bytes());
        assert_eq!(encode_frame(&GreetRequest::CreateSession { username: "me".into() }), expected);
    }

    #[test]
    fn decodes_man_page_payload() {
        let req: GreetRequest = decode_payload(br#"{"type": "create_session", "username": "me"}"#).unwrap();
        assert_eq!(req, GreetRequest::CreateSession { username: "me".into() });
    }

    #[test]
    fn rejects_oversized_frames() {
        let err = frame_len(70_000u32.to_ne_bytes()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(frame_len(41u32.to_ne_bytes()).unwrap(), 41);
    }

    #[test]
    fn auth_message_round_trips() {
        let msg =
            GreetResponse::AuthMessage { auth_message_type: AuthMessageType::Secret, auth_message: "Password:".into() };
        let mut buf = Vec::new();
        write_frame(&mut buf, &msg).unwrap();
        let back: GreetResponse = read_frame(&mut Cursor::new(buf)).unwrap();
        assert_eq!(back, msg);
    }
}
