use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::greet;
use crate::profile::LoginProfile;

pub const SOCKET_ENV: &str = "MOJAVE_UNLOCK_SOCK";
pub const MAX_REQUEST: usize = 4096;
pub const MAX_WALLPAPER: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnlockRequest {
    Verify { password: String },
    PublishProfile { profile: LoginProfile },
    PublishWallpaper { len: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnlockResponse {
    Success,
    Failed { retry_in: u32 },
    Wait { retry_in: u32 },
    Error { message: String },
}

pub fn request_len(header: [u8; 4]) -> io::Result<usize> {
    let len = u32::from_ne_bytes(header) as usize;
    if len > MAX_REQUEST {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unlock request too large"));
    }
    Ok(len)
}

pub fn wipe(mut s: String) {
    unsafe { s.as_bytes_mut() }.fill(0);
}

fn call(path: &Path, frame: &mut [u8], body: &[u8], timeout: Duration) -> io::Result<UnlockResponse> {
    let sent = UnixStream::connect(path).and_then(|mut s| {
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        s.write_all(frame)?;
        s.write_all(body)?;
        Ok(s)
    });
    frame.fill(0);
    let mut stream = sent?;
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    let mut payload = vec![0u8; greet::frame_len(header)?];
    stream.read_exact(&mut payload)?;
    greet::decode_payload(&payload)
}

pub fn verify(path: &Path, password: String, timeout: Duration) -> io::Result<UnlockResponse> {
    let request = UnlockRequest::Verify { password };
    let mut frame = greet::encode_frame(&request);
    if let UnlockRequest::Verify { password } = request {
        wipe(password);
    }
    call(path, &mut frame, &[], timeout)
}

pub fn publish_profile(path: &Path, profile: &LoginProfile, timeout: Duration) -> io::Result<UnlockResponse> {
    let mut frame = greet::encode_frame(&UnlockRequest::PublishProfile { profile: profile.clone() });
    if frame.len() - 4 > MAX_REQUEST {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "login profile too large"));
    }
    call(path, &mut frame, &[], timeout)
}

pub fn publish_wallpaper(path: &Path, png: &[u8], timeout: Duration) -> io::Result<UnlockResponse> {
    if png.len() > MAX_WALLPAPER {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "login wallpaper too large"));
    }
    let mut frame = greet::encode_frame(&UnlockRequest::PublishWallpaper { len: png.len() as u32 });
    call(path, &mut frame, png, timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn wire_format_is_stable() {
        let json = br#"{"type":"verify","password":"p\"w"}"#;
        let mut expected = (json.len() as u32).to_ne_bytes().to_vec();
        expected.extend_from_slice(json);
        assert_eq!(greet::encode_frame(&UnlockRequest::Verify { password: "p\"w".into() }), expected);
        let resp: UnlockResponse = greet::decode_payload(br#"{"type":"failed","retry_in":4}"#).unwrap();
        assert_eq!(resp, UnlockResponse::Failed { retry_in: 4 });
    }

    #[test]
    fn the_largest_valid_profile_fits_one_request() {
        use crate::config::Placement;
        use crate::profile::{LoginOutput, MAX_FONT_NAME, MAX_OUTPUT_NAME, MAX_OUTPUTS};
        use crate::system::Resolution;
        let p = LoginProfile {
            ui_font: "F".repeat(MAX_FONT_NAME),
            mono_font: "M".repeat(MAX_FONT_NAME),
            latitude: Some(-89),
            longitude: Some(-179),
            outputs: (0..MAX_OUTPUTS)
                .map(|i| LoginOutput {
                    name: format!("{i:X>width$}", width = MAX_OUTPUT_NAME),
                    enabled: true,
                    mode: Some(Resolution { width: 16384, height: 16384 }),
                    placement: Placement::Mirror,
                    primary: true,
                })
                .collect(),
            ..LoginProfile::default()
        }
        .validated();
        assert_eq!(p.outputs.len(), MAX_OUTPUTS);
        let frame = greet::encode_frame(&UnlockRequest::PublishProfile { profile: p });
        assert!(frame.len() - 4 <= MAX_REQUEST, "{} bytes", frame.len() - 4);
    }

    #[test]
    fn requests_are_bounded() {
        assert_eq!(request_len(4096u32.to_ne_bytes()).unwrap(), 4096);
        let err = request_len(4097u32.to_ne_bytes()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(request_len(u32::MAX.to_ne_bytes()).is_err());
    }

    #[test]
    fn verify_round_trips_over_a_socket() {
        let dir = std::env::temp_dir().join(format!("mojave-unlock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut header = [0u8; 4];
            s.read_exact(&mut header).unwrap();
            let mut payload = vec![0u8; request_len(header).unwrap()];
            s.read_exact(&mut payload).unwrap();
            let req: UnlockRequest = greet::decode_payload(&payload).unwrap();
            greet::write_frame(&mut s, &UnlockResponse::Wait { retry_in: 2 }).unwrap();
            req
        });
        let resp = verify(&path, "hunter2".into(), Duration::from_secs(5)).unwrap();
        assert_eq!(resp, UnlockResponse::Wait { retry_in: 2 });
        assert_eq!(server.join().unwrap(), UnlockRequest::Verify { password: "hunter2".into() });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
