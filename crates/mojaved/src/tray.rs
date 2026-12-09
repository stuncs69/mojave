#[cfg(feature = "dbus")]
pub(crate) mod bus;
#[cfg(feature = "dbus")]
mod menu;
#[cfg(feature = "dbus")]
mod sni;

#[cfg(feature = "dbus")]
pub use sni::{TrayState, handle, serve};

#[cfg(not(feature = "dbus"))]
mod disabled {
    use std::marker::PhantomData;

    use mojave_core::ipc::{Request, Response};

    use crate::daemon::Daemon;

    #[derive(Default)]
    pub struct TrayState(PhantomData<()>);

    impl TrayState {
        fn unavailable(&self) -> Response {
            Response::Error { message: "the system tray needs mojaved built with the dbus feature".into() }
        }
    }

    pub async fn handle(daemon: &Daemon, _request: Request) -> Response {
        daemon.tray.unavailable()
    }
}

#[cfg(not(feature = "dbus"))]
pub use disabled::{TrayState, handle};
