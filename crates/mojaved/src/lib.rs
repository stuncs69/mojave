mod actions;
mod appearance;
mod autostart;
mod clock;
mod daemon;
#[cfg(feature = "dbus")]
mod dbus;
mod devd;
mod engine;
mod hardware;
mod hub;
mod lock;
mod mpris;
mod power;
mod publish;
#[cfg(feature = "dbus")]
mod screensaver;
mod server;
mod tasks;
mod tray;
mod wallpaper;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use mojave_platform::Platform;
use tokio::sync::mpsc;

use crate::daemon::Daemon;

pub struct Options {
    pub socket: PathBuf,
    pub config: PathBuf,
    pub platform: Platform,
    pub autostart: bool,
}

impl Options {
    pub fn from_env() -> Self {
        Self {
            socket: mojave_core::paths::socket_path(),
            config: mojave_core::paths::config_file(),
            platform: Platform::native(),
            autostart: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Reload,
    Shutdown,
}

pub async fn run(options: Options, mut control: mpsc::Receiver<Control>) -> io::Result<()> {
    let listener = server::bind(&options.socket)?;
    let daemon = Arc::new(Daemon::new(lock::supervise(options.platform), options.config));
    eprintln!(
        "mojaved: listening on {} (platform {}, config {})",
        options.socket.display(),
        daemon.platform.name,
        daemon.config_path.display()
    );

    let mut tasks = vec![
        tokio::spawn(appearance::task(daemon.clone())),
        tokio::spawn(tasks::system(daemon.clone())),
        tokio::spawn(tasks::config_poll(daemon.clone())),
        tokio::spawn(power::battery(daemon.clone())),
        tokio::spawn(power::idle(daemon.clone())),
        tokio::spawn(hardware::task(daemon.clone())),
        tokio::spawn(publish::task(daemon.clone())),
    ];
    #[cfg(feature = "dbus")]
    tasks.extend([
        tokio::spawn(dbus::serve(daemon.clone())),
        tokio::spawn(tray::serve(daemon.clone())),
        tokio::spawn(screensaver::serve(daemon.clone())),
    ]);
    #[cfg(target_os = "freebsd")]
    tasks.push(tokio::spawn(devd::watch(daemon.clone())));
    if options.autostart {
        tasks.push(tokio::spawn(autostart::run(daemon.clone())));
    }
    tasks::watch_workspaces(&daemon);

    let serve = server::serve(listener, daemon.clone());
    tokio::pin!(serve);
    let result = loop {
        tokio::select! {
            r = &mut serve => break r,
            c = control.recv() => match c {
                Some(Control::Reload) => {
                    let _ = daemon.reload();
                }
                Some(Control::Shutdown) | None => break Ok(()),
            },
        }
    };
    for t in tasks.drain(..) {
        t.abort();
    }
    match std::fs::remove_file(&options.socket) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            eprintln!("mojaved: removing {}: {e}", options.socket.display());
        }
        _ => {}
    }
    result
}
