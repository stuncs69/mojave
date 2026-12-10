pub mod auth;
pub mod config;
pub mod pam;
pub mod profiles;
mod server;
pub mod unlock;
pub mod utmp;
pub mod worker;
pub mod xauth;
pub mod xserver;

use std::io;
use std::path::PathBuf;
use std::time::Duration;

pub use config::LoginConfig;

pub struct Options {
    pub dev: bool,
    pub config: LoginConfig,
    pub run_dir: PathBuf,
    pub auth_failure_delay: Duration,
    pub greeter_exit_timeout: Duration,
    pub greeter_cmd: Vec<String>,
}

pub async fn run(opts: Options, shutdown: tokio::sync::watch::Receiver<bool>) -> io::Result<()> {
    server::run(opts, shutdown).await
}
