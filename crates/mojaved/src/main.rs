use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use mojaved::{Control, Options};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;

const USAGE: &str = "usage: mojaved [--socket PATH] [--config PATH]

Mojave Adaptive session daemon.

  --socket PATH   listen here instead of $MOJAVE_SOCKET or the runtime directory
  --config PATH   use this config file instead of $MOJAVE_CONFIG or ~/.config/mojave/config.toml

Signals: SIGHUP reloads the config, SIGINT/SIGTERM stop the daemon.";

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Options, String> {
    let mut options = Options::from_env();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().map(PathBuf::from).ok_or_else(|| format!("{name} needs a path"));
        match arg.to_str() {
            Some("--socket") => options.socket = value("--socket")?,
            Some("--config") => options.config = value("--config")?,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            Some("-V" | "--version") => {
                println!("mojaved {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            _ => return Err(format!("unexpected argument `{}`\n\n{USAGE}", arg.to_string_lossy())),
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    let options = match parse_args(std::env::args_os().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("mojaved: {e}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("mojaved: cannot start runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let (tx, rx) = mpsc::channel(4);
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        tokio::spawn(async move {
            loop {
                let control = tokio::select! {
                    _ = interrupt.recv() => Control::Shutdown,
                    _ = terminate.recv() => Control::Shutdown,
                    _ = hangup.recv() => Control::Reload,
                };
                if control == Control::Shutdown {
                    eprintln!("mojaved: shutting down");
                }
                if tx.send(control).await.is_err() || control == Control::Shutdown {
                    break;
                }
            }
        });
        mojaved::run(options, rx).await
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mojaved: {e}");
            ExitCode::FAILURE
        }
    }
}
