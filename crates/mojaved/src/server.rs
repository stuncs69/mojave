use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use mojave_core::ipc::{ClientMessage, Response, ServerMessage, encode};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::daemon::{Caller, Daemon};
use crate::hub::QUEUE_LEN;

const MAX_LINE: usize = 256 * 1024;

pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        if dir == mojave_core::paths::runtime_dir() {
            secure_runtime_dir(dir)?;
        }
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_socket() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ));
        }
        Ok(_) => {
            if std::os::unix::net::UnixStream::connect(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("another mojaved is already running on {}", path.display()),
                ));
            }
            std::fs::remove_file(path)?;
            eprintln!("mojaved: removed stale socket {}", path.display());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn secure_runtime_dir(dir: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(dir)?;

    let uid = unsafe { libc::getuid() };
    if meta.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} belongs to another user", dir.display()),
        ));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub async fn serve(listener: UnixListener, daemon: Arc<Daemon>) -> io::Result<()> {
    let mut connections = JoinSet::new();
    let mut next_id = 1u64;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let (daemon, id) = (daemon.clone(), next_id);
                next_id += 1;
                connections.spawn(async move {
                    if let Err(e) = connection(stream, &daemon, id).await {
                        eprintln!("mojaved: client {id}: {e}");
                    }
                    daemon.hub.unsubscribe(id);
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn connection(stream: UnixStream, daemon: &Daemon, id: u64) -> io::Result<()> {
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd);
    let (queue, mut events) = mpsc::channel(QUEUE_LEN);
    let mut caller = Caller { id, queue: Some(queue) };
    let mut buf = Vec::new();
    loop {
        let mut limited = (&mut rd).take((MAX_LINE + 1 - buf.len()) as u64);
        tokio::select! {

            read = limited.read_until(b'\n', &mut buf) => {
                if read? == 0 {
                    return Ok(());
                }
                if buf.last() == Some(&b'\n') {
                    let reply = reply(daemon, &buf, &mut caller).await;
                    buf.clear();
                    if let Some(reply) = reply {
                        wr.write_all(reply.as_bytes()).await?;
                    }
                } else if buf.len() > MAX_LINE {
                    let msg = ServerMessage::Reply {
                        id: 0,
                        response: Response::Error { message: format!("request exceeds {MAX_LINE} bytes") },
                    };
                    wr.write_all(encode(&msg).as_bytes()).await?;
                    return Ok(());
                }
            }
            event = events.recv(), if caller.queue.is_none() => match event {
                Some(line) => wr.write_all(line.as_bytes()).await?,

                None => return Ok(()),
            },
        }
    }
}

async fn reply(daemon: &Daemon, line: &[u8], caller: &mut Caller) -> Option<String> {
    let line = line.trim_ascii();
    if line.is_empty() {
        return None;
    }
    let (id, response) = match serde_json::from_slice::<ClientMessage>(line) {
        Ok(msg) => (msg.id, daemon.handle(msg.request, caller).await),
        Err(e) => {
            let id =
                serde_json::from_slice::<serde_json::Value>(line).ok().and_then(|v| v.get("id")?.as_u64()).unwrap_or(0);
            (id, Response::Error { message: format!("invalid request: {e}") })
        }
    };
    Some(encode(&ServerMessage::Reply { id, response }))
}
