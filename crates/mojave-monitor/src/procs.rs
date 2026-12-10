use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use mojave_core::UiStyle;
use mojave_core::system::ProcessInfo;
use mojave_platform::Signal;
use mojave_ui::widgets::{self, hbox, label, vbox};
use mojave_ui::{Ctx, Icon, format};

const REFRESH: Duration = Duration::from_secs(3);

const LIMIT: usize = 4096;

const MESSAGE_TTL: Duration = Duration::from_secs(10);

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Proc)]
    pub struct Proc {
        pub(super) pid: Cell<u32>,
        pub(super) cpu: Cell<f32>,
        pub(super) memory: Cell<u64>,
        #[property(get)]
        pub(super) pid_text: RefCell<String>,
        #[property(get)]
        pub(super) name: RefCell<String>,
        #[property(get)]
        pub(super) user: RefCell<String>,
        #[property(get)]
        pub(super) command: RefCell<String>,
        #[property(get)]
        pub(super) cpu_text: RefCell<String>,
        #[property(get)]
        pub(super) memory_text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Proc {
        const NAME: &'static str = "MojaveMonitorProc";
        type Type = super::Proc;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Proc {}
}

glib::wrapper! {
    pub struct Proc(ObjectSubclass<imp::Proc>);
}

impl Proc {
    fn new(p: &ProcessInfo) -> Self {
        let this: Self = glib::Object::new();
        let imp = this.imp();
        imp.pid.set(p.pid);
        imp.cpu.set(p.cpu);
        imp.memory.set(p.memory);
        *imp.pid_text.borrow_mut() = p.pid.to_string();
        *imp.name.borrow_mut() = p.name.clone();
        *imp.user.borrow_mut() = p.user.clone().unwrap_or_else(|| "—".into());
        *imp.command.borrow_mut() = p.command.clone();
        *imp.cpu_text.borrow_mut() = cpu_text(p.cpu);
        *imp.memory_text.borrow_mut() = format::bytes(p.memory);
        this
    }

    fn update(&self, p: &ProcessInfo) {
        let imp = self.imp();
        if imp.cpu.replace(p.cpu) != p.cpu {
            let t = cpu_text(p.cpu);
            if *imp.cpu_text.borrow() != t {
                *imp.cpu_text.borrow_mut() = t;
                self.notify_cpu_text();
            }
        }
        if imp.memory.replace(p.memory) != p.memory {
            *imp.memory_text.borrow_mut() = format::bytes(p.memory);
            self.notify_memory_text();
        }
    }
}

fn cpu_text(cpu: f32) -> String {
    format!("{cpu:.1}")
}

fn matches(query: &str, pid: u32, name: &str, user: &str) -> bool {
    query.is_empty()
        || contains_ci(name, query)
        || contains_ci(user, query)
        || (query.bytes().all(|b| b.is_ascii_digit()) && pid.to_string().starts_with(query))
}

fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    hay.to_lowercase().contains(needle_lower)
}

fn cmp_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

fn sorter(f: impl Fn(&imp::Proc, &imp::Proc) -> std::cmp::Ordering + 'static) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| match (a.downcast_ref::<Proc>(), b.downcast_ref::<Proc>()) {
        (Some(a), Some(b)) => f(a.imp(), b.imp()).into(),
        _ => gtk::Ordering::Equal,
    })
}

fn column(
    title: &str,
    prop: &'static str,
    numeric: bool,
    width: Option<i32>,
    sort: gtk::CustomSorter,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        let Some(item) = obj.downcast_ref::<gtk::ListItem>() else { return };
        let l = gtk::Label::new(None);
        l.set_xalign(if numeric { 1.0 } else { 0.0 });
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if numeric {
            l.add_css_class("mj-num");
        }
        let row = item.property_expression("item");
        row.chain_property::<Proc>(prop).bind(&l, "label", gtk::Widget::NONE);
        if prop == "name" {
            row.chain_property::<Proc>("command").bind(&l, "tooltip-text", gtk::Widget::NONE);
        }
        item.set_child(Some(&l));
    });
    let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    col.set_sorter(Some(&sort));
    col.set_resizable(true);
    match width {
        Some(w) => col.set_fixed_width(w),
        None => col.set_expand(true),
    }
    col
}

pub struct Processes {
    pub widget: gtk::Box,
    ctx: Ctx,
    store: gio::ListStore,
    query: Rc<RefCell<String>>,
    filter: gtk::CustomFilter,
    filtered: gtk::FilterListModel,
    sorter: Option<gtk::Sorter>,
    selection: gtk::SingleSelection,
    stack: gtk::Stack,
    empty: gtk::Box,
    confirm: gtk::Label,
    message: gtk::Label,
    count: gtk::Label,
    message_at: Cell<Option<Instant>>,
    target: RefCell<Option<(u32, String)>>,
    timer: RefCell<Option<glib::SourceId>>,
    inflight: Cell<bool>,
    loaded: Cell<bool>,
}

impl Processes {
    pub fn new(ctx: &Ctx) -> Rc<Self> {
        let store = gio::ListStore::new::<Proc>();
        let query = Rc::new(RefCell::new(String::new()));
        let q = query.clone();
        let filter = gtk::CustomFilter::new(move |obj| {
            let q = q.borrow();
            obj.downcast_ref::<Proc>().is_some_and(|p| {
                let p = p.imp();
                matches(&q, p.pid.get(), &p.name.borrow(), &p.user.borrow())
            })
        });
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));

        let view = gtk::ColumnView::new(None::<gtk::SingleSelection>);
        view.set_show_row_separators(false);
        view.set_show_column_separators(false);
        view.set_reorderable(false);
        let pid = column("PID", "pid-text", true, Some(64), sorter(|a, b| a.pid.get().cmp(&b.pid.get())));
        let name = column("Name", "name", false, None, sorter(|a, b| cmp_ci(&a.name.borrow(), &b.name.borrow())));
        let user = column("User", "user", false, Some(92), sorter(|a, b| cmp_ci(&a.user.borrow(), &b.user.borrow())));
        let cpu = column("CPU %", "cpu-text", true, Some(68), sorter(|a, b| a.cpu.get().total_cmp(&b.cpu.get())));
        let mem = column("Memory", "memory-text", true, Some(86), sorter(|a, b| a.memory.get().cmp(&b.memory.get())));
        for c in [&pid, &name, &user, &cpu, &mem] {
            view.append_column(c);
        }
        view.sort_by_column(Some(&cpu), gtk::SortType::Descending);
        let sorter = view.sorter();
        let sorted = gtk::SortListModel::new(Some(filtered.clone()), sorter.clone());
        let selection = gtk::SingleSelection::builder().autoselect(false).can_unselect(true).model(&sorted).build();
        view.set_model(Some(&selection));
        let scroller = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();

        let search = gtk::SearchEntry::builder().placeholder_text("Filter by name, user or PID").hexpand(true).build();
        search.update_property(&[gtk::accessible::Property::Label("Filter processes")]);

        let end_content = hbox(6);
        end_content.append(&widgets::console_text("[", &["mj-bracket"]));
        end_content.append(&mojave_ui::IconView::decorative(Icon::Close, 12).widget);
        end_content.append(&gtk::Label::new(Some("End process")));
        end_content.append(&widgets::console_text("]", &["mj-bracket"]));
        widgets::follow_style(&end_content, |b, s| b.set_spacing(if s == UiStyle::Console { 0 } else { 6 }));
        let end = gtk::MenuButton::builder().child(&end_content).sensitive(false).build();
        end.set_tooltip_text(Some("Send SIGTERM to the selected process (Delete)"));

        let confirm = label("", &["mj-heading"]);
        confirm.set_max_width_chars(32);
        confirm.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let hint = widgets::caption("Sends SIGTERM. Unsaved work in it may be lost.");
        hint.set_max_width_chars(32);
        let cancel = widgets::button(None, "Cancel");
        cancel.add_css_class("flat");
        let ok = widgets::button(None, "End process");
        ok.add_css_class("mj-primary");
        let buttons = hbox(6);
        buttons.append(&widgets::spacer());
        buttons.append(&cancel);
        buttons.append(&ok);
        let pop_box = vbox(6);
        pop_box.set_margin_top(4);
        pop_box.set_margin_bottom(4);
        pop_box.set_margin_start(4);
        pop_box.set_margin_end(4);
        pop_box.append(&confirm);
        pop_box.append(&hint);
        pop_box.append(&buttons);
        let popover = gtk::Popover::builder().child(&pop_box).build();
        end.set_popover(Some(&popover));

        let bar = widgets::toolbar();
        bar.append(&search);
        bar.append(&end);

        let empty = widgets::empty_state(Icon::Search, "", "");
        let stack = gtk::Stack::new();
        stack.add_named(&scroller, Some("list"));
        stack.add_named(&empty, Some("empty"));
        stack.set_vexpand(true);

        let message = label("", &["mj-caption"]);
        message.set_ellipsize(gtk::pango::EllipsizeMode::End);
        message.set_hexpand(true);
        let count = label("", &["mj-num"]);
        let status = hbox(8);
        status.add_css_class("mj-statusline");
        status.append(&message);
        status.append(&count);

        let widget = vbox(0);
        widget.add_css_class("mj-surface");
        widget.append(&bar);
        widget.append(&stack);
        widget.append(&status);

        let this = Rc::new(Self {
            widget,
            ctx: ctx.clone(),
            store,
            query,
            filter,
            filtered,
            sorter,
            selection: selection.clone(),
            stack,
            empty,
            confirm,
            message,
            count,
            message_at: Cell::new(None),
            target: RefCell::new(None),
            timer: RefCell::new(None),
            inflight: Cell::new(false),
            loaded: Cell::new(false),
        });

        let weak = Rc::downgrade(&this);
        search.connect_search_changed(move |e| {
            if let Some(t) = weak.upgrade() {
                *t.query.borrow_mut() = e.text().trim().to_lowercase();
                t.filter.changed(gtk::FilterChange::Different);
                t.update_count();
            }
        });
        let e = end.clone();
        selection.connect_selected_item_notify(move |s| e.set_sensitive(s.selected_item().is_some()));
        let weak = Rc::downgrade(&this);
        popover.connect_show(move |_| {
            if let Some(t) = weak.upgrade() {
                t.prepare_confirm();
            }
        });
        let p = popover.clone();
        cancel.connect_clicked(move |_| p.popdown());
        let weak = Rc::downgrade(&this);
        ok.connect_clicked(move |_| {
            popover.popdown();
            if let Some(t) = weak.upgrade() {
                t.terminate();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Delete && end.is_sensitive() {
                end.popup();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        view.add_controller(keys);
        this.update_count();
        this
    }

    pub fn start(self: &Rc<Self>) {
        if self.timer.borrow().is_some() {
            return;
        }
        self.refresh();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local(REFRESH, move || match weak.upgrade() {
            Some(t) => {
                t.refresh();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        *self.timer.borrow_mut() = Some(id);
    }

    pub fn stop(&self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.inflight.replace(true) {
            return;
        }
        let system = self.ctx.platform.system.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || system.processes(LIMIT)).await;
            let Some(t) = weak.upgrade() else { return };
            t.inflight.set(false);
            if let Ok(list) = res {
                t.apply(list);
            }
        });
    }

    fn apply(&self, list: Vec<ProcessInfo>) {
        let mut fresh: HashMap<u32, ProcessInfo> = list.into_iter().map(|p| (p.pid, p)).collect();
        let mut i = self.store.n_items();
        while i > 0 {
            i -= 1;
            let Some(item) = self.store.item(i).and_downcast::<Proc>() else { continue };
            let pid = item.imp().pid.get();

            match fresh.get(&pid).filter(|p| *item.imp().name.borrow() == p.name) {
                Some(p) => {
                    item.update(p);
                    fresh.remove(&pid);
                }
                None => self.store.remove(i),
            }
        }
        let added: Vec<Proc> = fresh.values().map(Proc::new).collect();
        self.store.extend_from_slice(&added);

        if let Some(s) = &self.sorter {
            s.changed(gtk::SorterChange::Different);
        }
        self.loaded.set(true);
        if self.message_at.get().is_some_and(|at| at.elapsed() >= MESSAGE_TTL) {
            self.set_message("", false);
        }
        self.update_count();
    }

    fn update_count(&self) {
        let total = self.store.n_items();
        let shown = self.filtered.n_items();
        self.count.set_text(&match (self.loaded.get(), self.query.borrow().is_empty()) {
            (false, _) => "Loading…".into(),
            (true, true) => format!("{total} processes"),
            (true, false) => format!("{shown} of {total}"),
        });
        let (title, hint) = if !self.loaded.get() || shown > 0 {
            self.stack.set_visible_child_name("list");
            return;
        } else if total == 0 {
            ("No process data", "The platform backend returned no processes; check its permissions.")
        } else {
            ("No matching process", "Search by part of a name, a user, or the start of a PID.")
        };
        set_empty_text(&self.empty, title, hint);
        self.stack.set_visible_child_name("empty");
    }

    fn prepare_confirm(&self) {
        let target = self.selection.selected_item().and_downcast::<Proc>().map(|p| (p.imp().pid.get(), p.name()));
        match &target {
            Some((pid, name)) => self.confirm.set_text(&format!("End {name} ({pid})?")),
            None => self.confirm.set_text("No process selected"),
        }
        *self.target.borrow_mut() = target;
    }

    fn terminate(self: &Rc<Self>) {
        let Some((pid, name)) = self.target.take() else { return };
        let system = self.ctx.platform.system.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || system.signal(pid, Signal::Terminate)).await;
            let Some(t) = weak.upgrade() else { return };
            match res {
                Ok(Ok(())) => t.set_message(&format!("Sent SIGTERM to {name} ({pid})"), false),
                Ok(Err(e)) => t.set_message(&format!("Could not end {name} ({pid}): {e}"), true),
                Err(_) => t.set_message(&format!("Could not end {name} ({pid}): the signal thread crashed"), true),
            }
            t.refresh();
        });
    }

    fn set_message(&self, text: &str, error: bool) {
        self.message.set_text(text);
        self.message.set_tooltip_text((!text.is_empty()).then_some(text));
        if error {
            self.message.add_css_class("mj-accent-text");
        } else {
            self.message.remove_css_class("mj-accent-text");
        }
        self.message_at.set((!text.is_empty()).then(Instant::now));
    }
}

fn set_empty_text(empty: &gtk::Box, title: &str, hint: &str) {
    let t = empty.first_child().and_then(|i| i.next_sibling());
    let h = t.as_ref().and_then(|t| t.next_sibling());
    if let Some(t) = t.and_downcast::<gtk::Label>() {
        t.set_text(title);
    }
    if let Some(h) = h.and_downcast::<gtk::Label>() {
        h.set_text(hint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matches_name_user_and_pid_prefix() {
        assert!(matches("", 1, "launchd", "root"));
        assert!(matches("fire", 812, "Firefox", "tim"));
        assert!(matches("ROOT".to_lowercase().as_str(), 1, "launchd", "root"));
        assert!(matches("81", 812, "Firefox", "tim"));
        assert!(!matches("12", 812, "Firefox", "tim"));
        assert!(!matches("zsh", 812, "Firefox", "tim"));
    }

    #[test]
    fn name_sort_ignores_case() {
        use std::cmp::Ordering::*;
        assert_eq!(cmp_ci("alpha", "Beta"), Less);
        assert_eq!(cmp_ci("Zsh", "zsh"), Equal);
    }
}
