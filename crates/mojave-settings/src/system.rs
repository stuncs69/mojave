use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use gtk::glib;
use gtk::prelude::*;
use mojave_core::ipc::{Request, Response};
use mojave_core::paths;
use mojave_theme::export;
use mojave_ui::format;
use mojave_ui::widgets;
use mojave_ui::{Ctx, Icon, daemon};

use crate::form::{self, group, row};

pub fn export_x11(dir: &Path, files: [(&str, String); 3]) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut written = Vec::with_capacity(files.len());
    for (name, text) in files {
        let path = dir.join(name);
        fs::write(&path, text)?;
        if name == "bspwmrc" {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        written.push(path);
    }
    Ok(written)
}

fn value_row(title: &str) -> (gtk::Box, gtk::Label) {
    let v = widgets::label("…", &["mj-dim"]);
    v.set_selectable(true);
    v.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    v.set_xalign(1.0);
    (row(title, &v, ""), v)
}

fn run_reported(status: &gtk::Label, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let status = status.clone();
    glib::spawn_future_local(async move {
        let r = gtk::gio::spawn_blocking(f).await.unwrap_or_else(|_| Err("worker thread panicked".into()));
        match r {
            Ok(()) => status.set_visible(false),
            Err(e) => {
                status.set_text(&e);
                status.set_visible(true);
            }
        }
    });
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();

    let keys = ["Hostname", "System", "Kernel", "Machine", "Processor", "Memory", "Backend"];
    let rows: Vec<(gtk::Box, gtk::Label)> = keys.iter().map(|k| value_row(k)).collect();
    group(&col, "Host", &rows.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    let values: Vec<gtk::Label> = rows.into_iter().map(|(_, v)| v).collect();
    let platform = ctx.platform.clone();
    let backend = platform.name;
    glib::spawn_future_local(async move {
        let Ok(h) = gtk::gio::spawn_blocking(move || platform.system.host()).await else {
            values[0].set_text("Host query failed");
            return;
        };
        let or_unknown = |s: &str| if s.is_empty() { "unknown".to_string() } else { s.to_string() };
        let texts = [
            or_unknown(&h.hostname),
            or_unknown(&h.os),
            or_unknown(&h.kernel),
            or_unknown(&h.machine),
            format!("{} × {}", or_unknown(&h.cpu_model), h.cpu_threads),
            format::bytes(h.memory_total),
            if h.simulated { format!("{backend} (simulated)") } else { backend.to_string() },
        ];
        for (l, t) in values.iter().zip(texts) {
            l.set_tooltip_text(Some(&t));
            l.set_text(&t);
        }
    });

    let path = ctx.config.path().cloned().unwrap_or_else(paths::config_file);
    let path_label = widgets::label(&path.display().to_string(), &["mj-mono", "mj-dim"]);
    path_label.set_selectable(true);
    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    path_label.set_tooltip_text(Some(&path.display().to_string()));
    let open = widgets::button(Some(Icon::Document), "Open");
    let reveal = widgets::button(Some(Icon::Folder), "Reveal");
    let actions = widgets::hstack(widgets::Gap::Sm);
    actions.append(&open);
    actions.append(&reveal);
    let file_row = row("Config file", &actions, "");
    file_row.append(&path_label);
    let file_status = widgets::caption("");
    file_status.add_css_class("mj-error");
    file_status.set_visible(false);
    file_row.append(&file_status);
    if ctx.config.path().is_none() {
        open.set_sensitive(false);
        reveal.set_sensitive(false);
        file_status.set_text("This session keeps its configuration in memory; nothing is saved.");
        file_status.set_visible(true);
    }
    let (apps, p, st) = (ctx.platform.apps.clone(), path.clone(), file_status.clone());
    open.connect_clicked(move |_| {
        let (apps, p) = (apps.clone(), p.clone());
        run_reported(&st, move || {
            if !p.exists() {
                return Err("No config file yet: change any setting to create it.".into());
            }
            apps.open(&p).map_err(|e| format!("Could not open: {e}"))
        });
    });
    let (apps, st) = (ctx.platform.apps.clone(), file_status.clone());
    reveal.connect_clicked(move |_| {
        let (apps, dir) = (apps.clone(), path.parent().map(Path::to_path_buf).unwrap_or_default());
        run_reported(&st, move || {
            fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
            apps.open(&dir).map_err(|e| format!("Could not open: {e}"))
        });
    });
    group(&col, "Configuration", &[file_row]);

    let daemon_state = widgets::label("Checking…", &["mj-dim"]);
    let daemon_detail = widgets::caption("");
    let check = widgets::icon_button(Icon::Refresh, "Check again");
    let daemon_box = widgets::hstack(widgets::Gap::Md);
    daemon_box.append(&daemon_state);
    daemon_box.append(&check);
    let daemon_row = row("mojaved", &daemon_box, "");
    daemon_row.append(&daemon_detail);
    let refresh = {
        let (state, detail) = (daemon_state.downgrade(), daemon_detail.downgrade());
        move || {
            let (state, detail) = (state.clone(), detail.clone());
            glib::spawn_future_local(async move {
                let r = daemon::request(Request::Status).await;
                let (Some(state), Some(detail)) = (state.upgrade(), detail.upgrade()) else { return };
                match r {
                    Ok(Response::Status(s)) => {
                        state.set_text(&format!("Running · v{}", s.version));
                        detail.set_text(&format!(
                            "pid {} · up {} · {} backend · {} subscribers · {} notifications",
                            s.pid,
                            format::uptime(s.uptime_secs),
                            s.platform,
                            s.subscribers,
                            s.notifications
                        ));
                    }
                    Ok(Response::Error { message }) => {
                        state.set_text("Error");
                        detail.set_text(&message);
                    }
                    Ok(other) => {
                        state.set_text("Unexpected reply");
                        detail.set_text(&format!("{other:?}"));
                    }
                    Err(e) => {
                        let down = matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused);
                        state.set_text(if down { "Not running" } else { "Unreachable" });
                        let why = if down {
                            format!("Nothing is listening on {}.", paths::socket_path().display())
                        } else {
                            format!("{e}.")
                        };
                        detail.set_text(&format!(
                            "{why} Apps work on their own; start mojaved to share notifications and appearance between them and to use mojavectl."
                        ));
                    }
                }
            });
        }
    };
    refresh();
    check.connect_clicked(move |_| refresh());
    group(&col, "Daemon", &[daemon_row]);

    let dir = paths::config_dir();
    let export_btn = widgets::button(Some(Icon::Download), "Export");
    export_btn.add_css_class("mj-primary");
    let export_row = row(
        "X11 configuration",
        &export_btn,
        &format!(
            "Writes bspwmrc, sxhkdrc and picom.conf to {} with the current colours, replacing existing files.",
            dir.display()
        ),
    );
    let report = widgets::caption("");
    report.add_css_class("mj-mono");
    report.set_selectable(true);
    report.set_visible(false);
    export_row.append(&report);
    let c = ctx.clone();
    export_btn.connect_clicked(move |_| {
        let cfg = c.config.get().clone();
        let tokens = c.theme.tokens();
        let files = [
            ("bspwmrc", export::bspwmrc(&cfg, &tokens)),
            ("sxhkdrc", export::sxhkdrc(&cfg)),
            ("picom.conf", export::picom_conf(&cfg)),
        ];
        match export_x11(&dir, files) {
            Ok(paths) => {
                report.remove_css_class("mj-error");
                let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                report.set_text(&format!("Wrote\n{}", list.join("\n")));
            }
            Err(e) => {
                report.add_css_class("mj-error");
                report.set_text(&format!("Export failed in {}: {e}", dir.display()));
            }
        }
        report.set_visible(true);
    });
    group(&col, "Export", &[export_row]);
    sw.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_writes_executable_bspwmrc() {
        let dir = std::env::temp_dir().join(format!("mojave-settings-export-{}", std::process::id()));
        let written = export_x11(
            &dir,
            [("bspwmrc", "#!/bin/sh\n".into()), ("sxhkdrc", "a\n".into()), ("picom.conf", "b\n".into())],
        )
        .unwrap();
        assert_eq!(written.len(), 3);
        let mode = fs::metadata(dir.join("bspwmrc")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert_eq!(fs::read_to_string(dir.join("picom.conf")).unwrap(), "b\n");
        fs::remove_dir_all(dir).unwrap();
    }
}
