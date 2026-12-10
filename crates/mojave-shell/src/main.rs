mod bar;
mod keys;
mod placement;
mod preview;
mod session;
mod shortcuts;
mod switcher;
mod tile_layout;
mod tray;
mod windows;

use std::process::ExitCode;

const USAGE: &str = "\
usage: mojave-shell [--preview [--live] [--greeter] [--speed N] [--at HH:MM] [--open LIST] [--screenshot FILE [--delay MS]]]

  (no flags)        run the statusbar for a real session (bspwm on FreeBSD)
  --preview         simulate the complete desktop in a window
  --live            preview with this machine's live data instead of simulated hardware
  --greeter         start at the login screen (mock login)
  --speed N         time-lapse: run the preview clock N times faster (e.g. 600)
  --at HH:MM        start the preview clock at this time of day
  --open LIST       open surfaces once the preview is up, comma separated: settings, files,
                    monitor, console, launcher, control, notifications, shortcuts, switcher,
                    notification (a sample with actions), osd. One popover at a time.
  --screenshot FILE render the preview to a PNG after --delay ms (default 2500), then quit
";

fn parse_hhmm(s: &str) -> Option<f64> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then(|| f64::from(h * 60 + m))
}

fn main() -> ExitCode {
    let mut preview = false;
    let mut opts = preview::Options {
        live: false,
        greeter: false,
        speed: None,
        at: None,
        open: Vec::new(),
        screenshot: None,
        delay_ms: 2500,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--preview" => preview = true,
            "--live" => opts.live = true,
            "--greeter" => opts.greeter = true,
            "--speed" => match args.next().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0) {
                Some(v) => opts.speed = Some(v),
                None => return usage_error("--speed needs a positive number"),
            },
            "--at" => match args.next().as_deref().and_then(parse_hhmm) {
                Some(m) => opts.at = Some(m),
                None => return usage_error("--at needs HH:MM"),
            },
            "--open" => match args.next().map(|v| preview::parse_open(&v)) {
                Some(Ok(list)) => opts.open = list,
                Some(Err(e)) => return usage_error(&e),
                None => return usage_error("--open needs a list of surfaces"),
            },
            "--screenshot" => match args.next() {
                Some(p) => opts.screenshot = Some(p),
                None => return usage_error("--screenshot needs a file path"),
            },
            "--delay" => match args.next().and_then(|v| v.parse().ok()) {
                Some(ms) => opts.delay_ms = ms,
                None => return usage_error("--delay needs milliseconds"),
            },
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown argument `{other}`")),
        }
    }
    if !preview
        && (opts.live
            || opts.greeter
            || opts.speed.is_some()
            || opts.at.is_some()
            || !opts.open.is_empty()
            || opts.screenshot.is_some())
    {
        return usage_error("--live, --greeter, --speed, --at, --open and --screenshot only apply to --preview");
    }
    let renderer = mojave_ui::window::init("mojave-shell");
    if !preview && renderer == mojave_core::config::RendererChoice::Software {
        eprintln!(
            "mojave-shell: no accelerated rendering (needs DRI3 and a /dev/dri render node); \
             Mojave uses GTK's cairo renderer. appearance.renderer overrides this."
        );
    }
    let code = if preview { preview::run(opts) } else { session::run() };
    if code == gtk::glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn usage_error(msg: &str) -> ExitCode {
    eprint!("mojave-shell: {msg}\n{USAGE}");
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    #[test]
    fn hhmm() {
        assert_eq!(super::parse_hhmm("17:45"), Some(1065.0));
        assert_eq!(super::parse_hhmm("24:00"), None);
        assert_eq!(super::parse_hhmm("7"), None);
    }

    #[test]
    fn open_list() {
        use super::preview::{Surface, parse_open};
        assert_eq!(parse_open("control, switcher,").unwrap(), [Surface::Control, Surface::Switcher]);
        assert!(parse_open("control,bogus").is_err());
    }
}
