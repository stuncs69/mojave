use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mojave_core::ipc::{Request, Response};
use mojave_core::unlock::SOCKET_ENV;
use mojave_greet::LOCK_APP_ID;
use mojave_greet::lock::{self, LockScreen, MockVerifier, SocketVerifier, Verifier};
use mojave_greet::users::{self, User};
use mojave_platform::Platform;
use mojave_platform::screenlock::{self, ALREADY_LOCKED, Hold, READY};
use mojave_ui::{Ctx, daemon, standalone, x11};

const USAGE: &str = "usage: mojave-lock [--demo]

  --demo   try the lock screen in a window (password: mojave); grabs nothing
  --help   show this help

Without --demo, mojave-lock covers every monitor, takes the keyboard and pointer, and has
mojave-login (the socket named by MOJAVE_UNLOCK_SOCK) check the password. It exits 3 when
the screen is already locked.";

const SEAL_EVERY: Duration = Duration::from_millis(100);
const GRAB_PATIENCE: Duration = Duration::from_secs(1);
const COUNT_EVERY: Duration = Duration::from_secs(15);

struct Screens {
    app: gtk::Application,
    ctx: Ctx,
    main: gtk::Window,
    covers: RefCell<Vec<gtk::Window>>,
    seal: RefCell<Option<x11::Seal>>,
}

impl Screens {
    fn arrange(&self) {
        let display = WidgetExt::display(&self.main);
        let primary = x11::primary_monitor(&display);
        if let Some(m) = &primary {
            if self.main.is_realized() {
                x11::reposition(&self.main, m);
            } else {
                x11::unmanage(&self.main, m);
            }
        }
        if self.seal.borrow().is_none() {
            *self.seal.borrow_mut() = x11::Seal::new(&self.main);
        }
        for cover in self.covers.take() {
            cover.destroy();
        }
        let monitors = display.monitors();
        let mut covers = Vec::new();
        for monitor in (0..monitors.n_items()).filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>()) {
            if Some(&monitor) == primary.as_ref() {
                continue;
            }
            let cover: gtk::Window = gtk::ApplicationWindow::builder()
                .application(&self.app)
                .decorated(false)
                .css_classes(["mojave"])
                .child(&lock::cover(&self.ctx))
                .build()
                .upcast();
            x11::unmanage(&cover, &monitor);
            cover.connect_close_request(|_| glib::Propagation::Stop);
            cover.present();
            covers.push(cover);
        }
        if let Some(seal) = self.seal.borrow_mut().as_mut() {
            seal.set_covers(&covers);
        }
        *self.covers.borrow_mut() = covers;
    }
}

fn announce_locked() {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{READY}").and_then(|()| out.flush());
}

fn keep_sealed(screens: Rc<Screens>) {
    let (started, announced) = (Instant::now(), Cell::new(false));
    let round = move || {
        let grabbed = screens.seal.borrow().as_ref().is_some_and(x11::Seal::tick);
        if !announced.get() && (grabbed || started.elapsed() >= GRAB_PATIENCE) {
            if !grabbed {
                eprintln!("mojave-lock: another client holds the keyboard or pointer; still trying");
            }
            announce_locked();
            announced.set(true);
        }
    };
    round();
    glib::timeout_add_local(SEAL_EVERY, move || {
        round();
        glib::ControlFlow::Continue
    });
}

fn count_notifications(screen: Rc<LockScreen>) {
    glib::spawn_future_local(async move {
        loop {
            if let Ok(Response::Status(status)) = daemon::request(Request::Status).await {
                screen.set_notifications(status.notifications);
            }
            glib::timeout_future(COUNT_EVERY).await;
        }
    });
}

fn main() -> ExitCode {
    mojave_ui::window::init("mojave-lock");
    let mut demo = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("mojave-lock: unknown argument `{other}`\n\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }

    let socket = std::env::var_os(SOCKET_ENV).filter(|s| !s.is_empty()).map(PathBuf::from);
    let hold = if demo {
        None
    } else {
        if socket.is_none() {
            eprintln!("mojave-lock: {SOCKET_ENV} is not set; run in a session mojave-login started, or use --demo");
            return ExitCode::from(2);
        }
        let path = screenlock::state_path();
        match Hold::acquire(&path) {
            Ok(Some(hold)) => Some(hold),
            Ok(None) => return ExitCode::from(ALREADY_LOCKED as u8),
            Err(e) => {
                eprintln!("mojave-lock: {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
    };
    let hold = Rc::new(RefCell::new(hold));
    let unlocked = Rc::new(Cell::new(false));

    let app = gtk::Application::builder().application_id(LOCK_APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let kept: RefCell<Option<Rc<LockScreen>>> = RefCell::default();
    let u = unlocked.clone();
    app.connect_activate(move |app| {
        let ctx = standalone::context(Platform::native(), false);
        let user = users::current().unwrap_or_else(|| User {
            name: std::env::var("USER").unwrap_or_else(|_| "user".into()),
            full_name: None,
            uid: 0,
        });
        let verifier: Rc<dyn Verifier> = match &socket {
            Some(path) if !demo => Rc::new(SocketVerifier(path.clone())),
            _ => Rc::new(MockVerifier::new("mojave")),
        };
        let screen = Rc::new(lock::build(&ctx, verifier, &user));
        *kept.borrow_mut() = Some(screen.clone());
        let window: gtk::Window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Mojave lock")
            .css_classes(["mojave"])
            .child(&screen.widget)
            .build()
            .upcast();
        let (hold, unlocked, a) = (hold.clone(), u.clone(), app.clone());
        screen.connect_unlocked(move || {
            if let Some(h) = hold.borrow_mut().take()
                && let Err(e) = h.release_unlocked()
            {
                eprintln!("mojave-lock: recording the unlock: {e}");
            }
            unlocked.set(true);
            a.quit();
        });

        if demo {
            screen.set_notifications(2);
            window.set_default_size(1280, 800);
            window.present();
            return;
        }
        if !x11::is_x11(&WidgetExt::display(&window)) {
            eprintln!("mojave-lock: the lock screen needs X11; try --demo");
            return app.quit();
        }
        window.set_decorated(false);
        window.connect_close_request(|_| glib::Propagation::Stop);
        let screens = Rc::new(Screens {
            app: app.clone(),
            ctx: ctx.clone(),
            main: window.clone(),
            covers: RefCell::default(),
            seal: RefCell::default(),
        });
        screens.arrange();
        if screens.seal.borrow().is_none() {
            eprintln!("mojave-lock: can't hold this display (no monitor, or GDK lacks its X11 functions)");
            return app.quit();
        }
        window.present();
        let s = Rc::downgrade(&screens);
        x11::on_monitors_changed(&WidgetExt::display(&window), move || {
            if let Some(s) = s.upgrade() {
                s.arrange();
            }
        });
        keep_sealed(screens);
        count_notifications(screen);
    });
    app.run_with_args::<&str>(&[]);
    if unlocked.get() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
