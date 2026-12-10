use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mojave_core::config::Action;
use mojave_core::ipc::{Client, Event, OsdKind, Request, Response, ServerMessage, Topic};
use mojave_core::notify::NewNotification;
use mojave_core::phase::{AppearanceMode, Phase, PhaseState};
use mojave_platform::Platform;
use mojaved::{Control, Options, run};
use tokio::sync::mpsc;

struct Daemon {
    dir: PathBuf,
    socket: PathBuf,
    config: PathBuf,
    control: mpsc::Sender<Control>,
    thread: Option<JoinHandle<io::Result<()>>>,
}

impl Daemon {
    fn start(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mjd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (socket, config) = (dir.join("d.sock"), dir.join("config.toml"));
        let d = Self::spawn(dir, socket, config);
        d.wait_ready();
        d
    }

    fn spawn(dir: PathBuf, socket: PathBuf, config: PathBuf) -> Self {
        let (control, rx) = mpsc::channel(1);
        let options =
            Options { socket: socket.clone(), config: config.clone(), platform: Platform::mock(), autostart: false };
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            rt.block_on(run(options, rx))
        });
        Self { dir, socket, config, control, thread: Some(thread) }
    }

    fn wait_ready(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while UnixStream::connect(&self.socket).is_err() {
            assert!(Instant::now() < deadline, "daemon did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn client(&self) -> Client {
        let c = Client::connect_to(&self.socket).unwrap();
        c.set_timeout(Some(Duration::from_secs(5))).unwrap();
        c
    }

    fn stop(mut self) -> io::Result<()> {
        let _ = self.control.blocking_send(Control::Shutdown);
        self.thread.take().unwrap().join().unwrap()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = self.control.blocking_send(Control::Shutdown);
            let _ = t.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn note(summary: &str) -> NewNotification {
    NewNotification { app: "test".into(), summary: summary.into(), ..Default::default() }
}

#[test]
fn requests_round_trip() {
    let d = Daemon::start("rt");
    let mut c = d.client();

    assert_eq!(c.call(Request::Ping).unwrap(), Response::Pong { version: mojave_core::ipc::PROTOCOL_VERSION });

    let Response::Notified { id } = c.call(Request::Notify(note("hello"))).unwrap() else { panic!() };
    c.call(Request::Notify(note("second"))).unwrap();
    let Response::Notifications(list) = c.call(Request::Notifications).unwrap() else { panic!() };
    let titles: Vec<_> = list.iter().map(|n| n.summary.as_str()).collect();
    assert_eq!(titles, ["second", "hello"]);
    assert_eq!(c.call(Request::Dismiss { id }).unwrap(), Response::Ok);
    assert!(matches!(c.call(Request::Dismiss { id }).unwrap(), Response::Error { .. }));

    let dusk = AppearanceMode::Fixed(Phase::Dusk);
    assert_eq!(c.call(Request::SetMode { mode: dusk }).unwrap(), Response::Ok);
    let Response::Appearance(a) = c.call(Request::Appearance).unwrap() else { panic!() };
    assert_eq!((a.mode, a.state), (dusk, PhaseState::fixed(Phase::Dusk)));
    assert!(a.next.is_none());

    assert_eq!(
        c.call(Request::SetConfig { key: "tiling.window_gap".into(), value: "10".into() }).unwrap(),
        Response::Ok
    );
    assert_eq!(
        c.call(Request::GetConfig { key: Some("tiling.window_gap".into()) }).unwrap(),
        Response::Config { value: "10".into() }
    );
    assert!(matches!(
        c.call(Request::SetConfig { key: "tiling.window_gap".into(), value: "wide".into() }).unwrap(),
        Response::Error { .. }
    ));

    let saved = mojave_core::Config::load(&d.config).unwrap();
    assert_eq!((saved.tiling.window_gap, saved.appearance.mode), (10, dusk));

    assert_eq!(c.call(Request::SetDoNotDisturb { enabled: true }).unwrap(), Response::Ok);
    let Response::Status(s) = c.call(Request::Status).unwrap() else { panic!() };
    assert!(s.do_not_disturb);
    assert_eq!((s.notifications, s.platform.as_str()), (1, "mock"));

    assert!(matches!(c.call(Request::SetTimeScale { scale: -1.0 }).unwrap(), Response::Error { .. }));
    assert_eq!(c.call(Request::FocusWorkspace { index: 2 }).unwrap(), Response::Ok);
    let Response::Workspaces(ws) = c.call(Request::Workspaces).unwrap() else { panic!() };
    assert!(ws[2].focused);
    assert!(matches!(c.call(Request::System).unwrap(), Response::System(_)));

    drop(c);
    let socket = d.socket.clone();
    d.stop().unwrap();
    assert!(!socket.exists(), "socket removed on shutdown");
}

#[test]
fn garbage_lines_get_errors_without_dropping_the_connection() {
    let d = Daemon::start("garbage");
    let mut stream = UnixStream::connect(&d.socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut exchange = |line: &str| -> ServerMessage {
        stream.write_all(line.as_bytes()).unwrap();
        let mut out = String::new();
        reader.read_line(&mut out).unwrap();
        serde_json::from_str(&out).unwrap()
    };

    let r = exchange("this is not json\n");
    assert!(matches!(r, ServerMessage::Reply { id: 0, response: Response::Error { .. } }), "{r:?}");
    let r = exchange("{\"id\":7,\"request\":{\"method\":\"warp_drive\"}}\n");
    assert!(matches!(r, ServerMessage::Reply { id: 7, response: Response::Error { .. } }), "{r:?}");
    let r = exchange("{\"id\":8,\"request\":{\"method\":\"ping\"}}\n");
    assert!(matches!(r, ServerMessage::Reply { id: 8, response: Response::Pong { .. } }), "{r:?}");
}

#[test]
fn subscribers_receive_their_topics() {
    let d = Daemon::start("sub");
    let mut listener = d.client();
    assert_eq!(
        listener.call(Request::Subscribe { topics: vec![Topic::Notifications, Topic::Actions] }).unwrap(),
        Response::Ok
    );

    let mut c = d.client();
    c.call(Request::SetConfig { key: "bar.height".into(), value: "30".into() }).unwrap();
    c.call(Request::Notify(note("ping"))).unwrap();
    c.call(Request::Action(Action::Launcher)).unwrap();
    c.call(Request::ClearNotifications).unwrap();

    match listener.next_event().unwrap() {
        Event::Notification { notification, popup } => {
            assert_eq!(notification.summary, "ping");
            assert!(popup);
        }
        e => panic!("unexpected {e:?}"),
    }
    assert_eq!(listener.next_event().unwrap(), Event::Action(Action::Launcher));
    assert_eq!(listener.next_event().unwrap(), Event::NotificationsCleared);
}

#[test]
fn invoked_action_is_announced_before_the_notification_closes() {
    let d = Daemon::start("invoke");
    let mut listener = d.client();
    listener.call(Request::Subscribe { topics: vec![Topic::Notifications] }).unwrap();

    let mut c = d.client();
    let n = NewNotification { actions: vec![("open".into(), "Open".into())], ..note("act") };
    let Response::Notified { id } = c.call(Request::Notify(n)).unwrap() else { panic!("not notified") };
    assert!(matches!(listener.next_event().unwrap(), Event::Notification { .. }));

    let bad = c.call(Request::InvokeAction { id, action: "nope".into() }).unwrap();
    assert!(matches!(bad, Response::Error { .. }), "{bad:?}");
    let missing = c.call(Request::InvokeAction { id: id + 100, action: "open".into() }).unwrap();
    assert!(matches!(missing, Response::Error { .. }), "{missing:?}");

    assert_eq!(c.call(Request::InvokeAction { id, action: "open".into() }).unwrap(), Response::Ok);
    assert_eq!(listener.next_event().unwrap(), Event::ActionInvoked { id, action: "open".into() });
    assert_eq!(listener.next_event().unwrap(), Event::NotificationClosed { id });
    let again = c.call(Request::InvokeAction { id, action: "open".into() }).unwrap();
    assert!(matches!(again, Response::Error { .. }), "{again:?}");
}

#[test]
fn volume_action_broadcasts_an_osd() {
    let d = Daemon::start("osd");
    let mut listener = d.client();
    listener.call(Request::Subscribe { topics: vec![Topic::Osd] }).unwrap();

    let mut c = d.client();
    let before = Platform::mock().audio.state().volume;
    assert_eq!(c.call(Request::Action(Action::VolumeUp)).unwrap(), Response::Ok);
    match listener.next_event().unwrap() {
        Event::Osd(osd) => {
            assert_eq!(osd.kind, OsdKind::Volume);
            assert!((osd.level - (before + 0.05)).abs() < 1e-4, "{osd:?}");
            assert!(!osd.muted);
        }
        e => panic!("unexpected {e:?}"),
    }
}

#[test]
fn stale_socket_is_replaced_and_live_one_refused() {
    let dir = std::env::temp_dir().join(format!("mjd-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("d.sock");

    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());

    let d = Daemon::spawn(dir.clone(), socket.clone(), dir.join("config.toml"));
    d.wait_ready();
    d.client().call(Request::Ping).unwrap();

    let second = Daemon::spawn(dir.join("unused"), socket.clone(), dir.join("config.toml"));
    let err = second.stop().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
    assert!(socket.exists(), "the live daemon's socket is untouched");
}
