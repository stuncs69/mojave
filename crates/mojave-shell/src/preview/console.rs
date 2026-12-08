use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};
use mojave_ui::widgets::{hbox, label, vbox};

pub struct Console {
    pub widget: gtk::Widget,
    pub title: Rc<RefCell<String>>,
}

struct State {
    cwd: PathBuf,
    history: Vec<String>,
    cursor: Cell<usize>,
    running: Option<gio::Subprocess>,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn tilde(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

fn path_env() -> String {
    let sys = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    match std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        Some(dir) => format!("{}:{sys}", dir.display()),
        None => sys,
    }
}

pub fn build(on_title: impl Fn() + 'static) -> Console {
    let state = Rc::new(RefCell::new(State { cwd: home(), history: Vec::new(), cursor: Cell::new(0), running: None }));
    let title = Rc::new(RefCell::new(format!("Console — {}", tilde(&home()))));

    let root = vbox(0);
    root.add_css_class("mj-console");
    let buffer = gtk::TextBuffer::new(None);
    let view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(10)
        .right_margin(10)
        .top_margin(8)
        .bottom_margin(8)
        .css_classes(["mj-mono"])
        .build();
    let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
    root.append(&scroll);

    let prompt_row = hbox(6);
    prompt_row.add_css_class("mj-statusline");
    let prompt = label(&format!("{} $", tilde(&home())), &["mj-mono", "mj-dim"]);
    let entry = gtk::Entry::builder().hexpand(true).css_classes(["mj-mono"]).placeholder_text("command").build();
    entry.update_property(&[gtk::accessible::Property::Label("Command")]);
    prompt_row.append(&prompt);
    prompt_row.append(&entry);
    root.append(&prompt_row);

    let append = {
        let buffer = buffer.clone();
        let view = view.clone();
        move |text: &str| {
            let mut end = buffer.end_iter();
            buffer.insert(&mut end, text);

            if buffer.line_count() > 2000 {
                let mut start = buffer.start_iter();
                let mut cut = buffer.iter_at_line(buffer.line_count() - 2000).unwrap_or(buffer.start_iter());
                buffer.delete(&mut start, &mut cut);
            }
            let mark = buffer.create_mark(None, &buffer.end_iter(), false);
            view.scroll_mark_onscreen(&mark);
            buffer.delete_mark(&mark);
        }
    };
    let append = Rc::new(append);
    append(&format!(
        "Commands run with /bin/sh in the shown directory. `cd`, `clear` are built in; this build's binaries ({}) are on PATH.\n",
        "mojavectl, mojaved"
    ));

    let on_title = Rc::new(on_title);
    {
        let state = state.clone();
        let append = append.clone();
        let prompt = prompt.clone();
        let title = title.clone();
        let buffer = buffer.clone();
        entry.connect_activate(move |e| {
            let cmd = e.text().trim().to_string();
            e.set_text("");
            if cmd.is_empty() {
                return;
            }
            let cwd = {
                let mut s = state.borrow_mut();
                s.history.push(cmd.clone());
                s.cursor.set(s.history.len());
                if s.running.is_some() {
                    drop(s);
                    append("busy: wait for the running command or press Escape to stop it\n");
                    return;
                }
                s.cwd.clone()
            };
            append(&format!("{} $ {cmd}\n", tilde(&cwd)));
            if cmd == "clear" {
                buffer.set_text("");
                return;
            }
            if cmd == "cd" || cmd.starts_with("cd ") {
                let arg = cmd[2..].trim();
                let target = match arg {
                    "" | "~" => home(),
                    a if a.starts_with("~/") => home().join(&a[2..]),
                    a => cwd.join(a),
                };
                match target.canonicalize() {
                    Ok(p) if p.is_dir() => {
                        prompt.set_text(&format!("{} $", tilde(&p)));
                        *title.borrow_mut() = format!("Console — {}", tilde(&p));
                        state.borrow_mut().cwd = p;
                        on_title();
                    }
                    _ => append(&format!("cd: {arg}: no such directory\n")),
                }
                return;
            }
            let launcher =
                gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE);
            launcher.set_cwd(&cwd);
            launcher.setenv("PATH", path_env(), true);
            launcher.setenv("TERM", "dumb", true);
            match launcher.spawn(&[
                std::ffi::OsStr::new("/bin/sh"),
                std::ffi::OsStr::new("-c"),
                std::ffi::OsStr::new(&cmd),
            ]) {
                Err(e) => append(&format!("sh: {e}\n")),
                Ok(proc) => {
                    state.borrow_mut().running = Some(proc.clone());
                    let state = state.clone();
                    let append = append.clone();
                    glib::spawn_future_local(async move {
                        let res = proc.communicate_utf8_future(None).await;
                        state.borrow_mut().running = None;
                        match res {
                            Ok((out, _)) => {
                                if let Some(out) = out {
                                    append(&out);
                                    if !out.is_empty() && !out.ends_with('\n') {
                                        append("\n");
                                    }
                                }
                                if proc.has_exited() && proc.exit_status() != 0 {
                                    append(&format!("[exit {}]\n", proc.exit_status()));
                                } else if proc.has_signaled() {
                                    append(&format!("[signal {}]\n", proc.term_sig()));
                                }
                            }
                            Err(e) => append(&format!("{e}\n")),
                        }
                    });
                }
            }
        });
    }

    let keys = gtk::EventControllerKey::new();
    {
        let state = state.clone();
        let entry2 = entry.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let s = state.borrow();
            match key {
                gtk::gdk::Key::Up | gtk::gdk::Key::Down if !s.history.is_empty() => {
                    let mut c = s.cursor.get();
                    if key == gtk::gdk::Key::Up {
                        c = c.saturating_sub(1);
                    } else {
                        c = (c + 1).min(s.history.len());
                    }
                    s.cursor.set(c);
                    entry2.set_text(s.history.get(c).map(String::as_str).unwrap_or(""));
                    entry2.set_position(-1);
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Escape if s.running.is_some() => {
                    if let Some(p) = &s.running {
                        p.force_exit();
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    entry.add_controller(keys);

    let click = gtk::GestureClick::new();
    let e = entry.clone();
    click.connect_released(move |_, _, _, _| {
        e.grab_focus();
    });
    view.add_controller(click);

    Console { widget: root.upcast(), title }
}
