use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gtk::glib::translate::{ToGlibPtr, from_glib_none};
use gtk::prelude::*;
use gtk::{gdk, gio};
use mojave_core::greet::SOCKET_ENV;
use mojave_greet::backend::{GreetdBackend, MockBackend};
use mojave_greet::users::{self, User};
use mojave_greet::{APP_ID, GreeterOptions, state};
use mojave_platform::Platform;
use mojave_platform::desktop_entry::{SessionEntry, scan_sessions, session_dirs};
use mojave_ui::standalone;
use mojave_ui::wallpaper::WallpaperView;

const NOTICE_ENV: &str = "MOJAVE_GREET_NOTICE";

type PrimaryMonitorFn = unsafe extern "C" fn(*mut gdk::ffi::GdkDisplay) -> *mut gdk::ffi::GdkMonitor;

fn primary_monitor(display: &gdk::Display) -> Option<gdk::Monitor> {
    let first = || display.monitors().item(0).and_downcast::<gdk::Monitor>();
    if !display.type_().name().contains("X11") {
        return first();
    }
    let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_primary_monitor".as_ptr()) };
    if sym.is_null() {
        return first();
    }
    let get = unsafe { std::mem::transmute::<*mut libc::c_void, PrimaryMonitorFn>(sym) };
    let ptr = unsafe { get(display.to_glib_none().0) };
    if ptr.is_null() { first() } else { Some(unsafe { from_glib_none(ptr) }) }
}

fn cover_other_monitors(app: &gtk::Application, ctx: &mojave_ui::Ctx, primary: &gdk::Monitor, main: &gtk::Window) {
    let Some(display) = gdk::Display::default() else { return };
    let monitors = display.monitors();
    for i in 0..monitors.n_items() {
        let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
        if &monitor == primary {
            continue;
        }
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .css_classes(["mojave"])
            .child(&WallpaperView::new(&ctx.theme).widget)
            .default_width(monitor.geometry().width())
            .default_height(monitor.geometry().height())
            .build();
        let main = main.downgrade();
        window.connect_is_active_notify(move |w| {
            if w.is_active()
                && let Some(main) = main.upgrade()
            {
                main.present();
            }
        });
        window.fullscreen_on_monitor(&monitor);
        window.present();
    }
}

const USAGE: &str = "usage: mojave-greet [--demo] [--windowed]

  --demo        mock login for trying the greeter (password: mojave); implies --windowed
  --windowed    open a normal window instead of covering the screen
  --help        show this help

Without --demo, the greeter connects to the login daemon socket named by GREETD_SOCK.";

fn options(demo: bool) -> Result<GreeterOptions, (String, u8)> {
    let sessions = scan_sessions(&session_dirs());
    if demo {
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "user".into());
        let sessions = if sessions.is_empty() {
            vec![SessionEntry {
                id: "mojave".into(),
                name: "Mojave".into(),
                comment: None,
                exec: "mojave-session".into(),
            }]
        } else {
            sessions
        };
        return Ok(GreeterOptions {
            backend: Rc::new(MockBackend::new(vec![user.clone()], "mojave")),
            users: vec![User { name: user, full_name: None }],
            sessions,
            state_path: None,
            hint: Some("Demo: password is “mojave”.".into()),
            notice: None,
        });
    }
    let Some(path) = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty()).map(PathBuf::from) else {
        return Err((format!("{SOCKET_ENV} is not set; run under mojave-login or use --demo"), 2));
    };
    let backend = GreetdBackend::connect(&path).map_err(|e| (format!("{}: {e}", path.display()), 1))?;
    Ok(GreeterOptions {
        backend: Rc::new(backend),
        users: users::local_users(),
        sessions,
        state_path: Some(state::default_path()),
        hint: None,
        notice: std::env::var(NOTICE_ENV).ok().filter(|n| !n.is_empty()),
    })
}

fn main() -> ExitCode {
    let (mut demo, mut windowed) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--windowed" => windowed = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("mojave-greet: unknown argument `{other}`\n\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    windowed |= demo;

    let opts = match options(demo) {
        Ok(o) => RefCell::new(Some(o)),
        Err((msg, code)) => {
            eprintln!("mojave-greet: {msg}");
            return ExitCode::from(code);
        }
    };

    let app = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let greeter = RefCell::new(None);
    app.connect_activate(move |app| {
        let Some(opts) = opts.borrow_mut().take() else { return };
        let ctx = standalone::context(Platform::native(), false);
        let g = mojave_greet::build(&ctx, opts);
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Mojave login")
            .css_classes(["mojave"])
            .child(&g.widget)
            .build();
        if windowed {
            window.set_default_size(1280, 800);
        } else {
            window.set_decorated(false);
            match gdk::Display::default().as_ref().and_then(primary_monitor) {
                Some(monitor) => {
                    window.set_default_size(monitor.geometry().width(), monitor.geometry().height());
                    cover_other_monitors(app, &ctx, &monitor, window.upcast_ref());
                    window.fullscreen_on_monitor(&monitor);
                }
                None => window.fullscreen(),
            }
        }
        let a = app.clone();
        g.connect_done(move || a.quit());
        *greeter.borrow_mut() = Some(g);
        window.present();
    });
    if app.run_with_args::<&str>(&[]) == gtk::glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
