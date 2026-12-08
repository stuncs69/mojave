use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use mojave_login::config::DEFAULT_PATH;
use mojave_login::{LoginConfig, Options, worker};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

const USAGE: &str = "\
usage: mojave-login [--config PATH] [--dev [--greeter PATH]]

  --config PATH   configuration file (default /usr/local/etc/mojave/login.toml)
  --dev           development run as the current user: no Xorg, no PAM (password: mojave),
                  greeter in a window, sessions run directly
  --greeter PATH  greeter binary for --dev (default: mojave-greet next to this binary)
  --help          show this help
";

fn usage_error(msg: &str) -> ExitCode {
    eprint!("mojave-login: {msg}\n{USAGE}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--session-worker") {
        worker::run_worker();
    }

    let mut config_path = PathBuf::from(DEFAULT_PATH);
    let mut dev = false;
    let mut greeter = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => match it.next() {
                Some(p) => config_path = PathBuf::from(p),
                None => return usage_error("--config needs a path"),
            },
            "--dev" => dev = true,
            "--greeter" => match it.next() {
                Some(p) => greeter = Some(p),
                None => return usage_error("--greeter needs a path"),
            },
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown argument `{other}`")),
        }
    }
    if greeter.is_some() && !dev {
        return usage_error("--greeter only applies to --dev");
    }

    let config = match LoginConfig::load(&config_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("mojave-login: {}: {e}", config_path.display());
            return ExitCode::FAILURE;
        }
    };
    if !dev && !cfg!(target_os = "freebsd") {
        eprintln!("mojave-login runs on FreeBSD; use --dev elsewhere");
        return ExitCode::FAILURE;
    }
    if !dev && unsafe { libc::geteuid() } != 0 {
        eprintln!("mojave-login must run as root (use --dev for a development run)");
        return ExitCode::FAILURE;
    }

    let (run_dir, greeter_cmd) = if dev {
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let greeter = greeter.unwrap_or_else(|| {
            let exe = std::env::current_exe().unwrap_or_default();
            exe.with_file_name("mojave-greet").display().to_string()
        });
        (std::env::temp_dir().join(format!("mojave-login-dev-{user}")), vec![greeter, "--windowed".into()])
    } else {
        (PathBuf::from("/var/run/mojave-login"), config.greeter.clone())
    };
    if greeter_cmd.is_empty() {
        eprintln!("mojave-login: {}: `greeter` must name a command", config_path.display());
        return ExitCode::FAILURE;
    }

    let opts = Options {
        dev,
        config,
        run_dir,
        auth_failure_delay: Duration::from_secs(2),
        greeter_exit_timeout: Duration::from_secs(10),
        greeter_cmd,
    };

    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("mojave-login: starting the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async move {
        let (tx, rx) = watch::channel(false);
        let mut term = signal(SignalKind::terminate())?;
        let mut int = signal(SignalKind::interrupt())?;
        tokio::spawn(async move {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
            let _ = tx.send(true);
            std::future::pending::<()>().await;
        });
        mojave_login::run(opts, rx).await
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mojave-login: {e}");
            ExitCode::FAILURE
        }
    }
}
