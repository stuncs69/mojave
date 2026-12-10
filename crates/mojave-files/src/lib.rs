mod devices;
mod model;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use mojave_core::UiStyle;
use mojave_ui::standalone::AppSpec;
use mojave_ui::theme::StyleLayers;
use mojave_ui::widgets::{self, empty_state, hbox, icon_button, label, vbox};
use mojave_ui::{Ctx, Icon, IconView, format, icons};

use model::{Column, Count, Entry};

pub const APP: AppSpec =
    AppSpec { name: "mojave-files", id: "org.mojave.Files", title: "Files", width: 900, height: 580 };

const ATTRS: &str =
    "standard::name,standard::display-name,standard::type,standard::size,standard::is-hidden,time::modified";
const CSS: &str = include_str!("files.css");
const LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

const SETTLE: Duration = Duration::from_millis(150);

const RELIST_AFTER: usize = 200;

pub fn build(ctx: &Ctx) -> gtk::Widget {
    build_at(ctx, home_dir())
}

pub fn build_at(ctx: &Ctx, dir: PathBuf) -> gtk::Widget {
    install_css(ctx);
    let (files, root) = Files::new(ctx);
    files.wire(&root);
    files.load(dir);
    root.upcast()
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn install_css(ctx: &Ctx) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        ctx.theme.add_style_layers(LAYERS);
    });
}

fn show_name(text: &gtk::Label, display: &str, is_dir: bool, style: UiStyle) {
    if is_dir && style == UiStyle::Console {
        text.set_text(&format!("{display}/"));
    } else {
        text.set_text(display);
    }
}

fn entry(obj: &glib::Object) -> std::cell::Ref<'_, Entry> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("list items are entries").borrow::<Entry>()
}

fn items(n: u32, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

type Submit = Rc<dyn Fn(&str)>;

struct Prompt {
    popover: gtk::Popover,
    title: gtk::Label,
    entry: gtk::Entry,
    ok: gtk::Button,
    error: gtk::Label,
    submit: RefCell<Option<Submit>>,
}

impl Prompt {
    fn new() -> Rc<Self> {
        let title = widgets::caption("");
        let entry = gtk::Entry::builder().width_chars(28).hexpand(true).build();
        let ok = gtk::Button::with_label("OK");
        ok.add_css_class("mj-primary");
        let row = hbox(6);
        row.append(&entry);
        row.append(&ok);
        let error = label("", &["mj-prompt-error"]);
        error.set_wrap(true);
        error.set_max_width_chars(40);
        error.set_visible(false);
        let content = vbox(6);
        content.add_css_class("mj-prompt");
        content.append(&title);
        content.append(&row);
        content.append(&error);
        let popover = gtk::Popover::builder().child(&content).position(gtk::PositionType::Bottom).build();
        let this = Rc::new(Self { popover, title, entry, ok, error, submit: RefCell::default() });
        let submit = glib::clone!(
            #[weak]
            this,
            move || {
                let f = this.submit.borrow().clone();
                if let Some(f) = f {
                    f(&this.entry.text());
                }
            }
        );
        let submit = Rc::new(submit);
        this.entry.connect_activate(glib::clone!(
            #[strong]
            submit,
            move |_| submit()
        ));
        this.ok.connect_clicked(move |_| submit());
        this.entry.connect_changed(glib::clone!(
            #[weak(rename_to = error)]
            this.error,
            move |_| error.set_visible(false)
        ));
        this
    }

    fn ask(&self, rect: gdk::Rectangle, title: &str, action: &str, text: &str, select: usize, submit: Submit) {
        self.title.set_text(title);
        self.ok.set_label(action);
        self.entry.set_text(text);
        self.error.set_visible(false);
        *self.submit.borrow_mut() = Some(submit);
        self.popover.set_pointing_to(Some(&rect));
        self.popover.popup();
        self.entry.grab_focus();
        self.entry.select_region(0, select as i32);
    }

    fn fail(&self, message: &str) {
        self.error.set_text(message);
        self.error.set_visible(true);
        self.entry.grab_focus();
    }

    fn close(&self) {
        self.submit.borrow_mut().take();
        self.popover.popdown();
    }
}

type Handler = fn(&Rc<Files>);

struct Files {
    ctx: Ctx,
    home: PathBuf,
    tz: glib::TimeZone,
    actions: gio::SimpleActionGroup,
    root: glib::WeakRef<gtk::Box>,
    cwd: RefCell<PathBuf>,
    back: RefCell<Vec<PathBuf>>,
    forward: RefCell<Vec<PathBuf>>,
    generation: Cell<u64>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
    loading: Cell<bool>,
    error: RefCell<Option<glib::Error>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    pending: RefCell<HashSet<OsString>>,
    settle: RefCell<Option<glib::SourceId>>,
    select_after: RefCell<Option<OsString>>,
    store: gio::ListStore,
    filter: gtk::CustomFilter,
    filtered: gtk::FilterListModel,
    selection: gtk::MultiSelection,
    needle: Rc<RefCell<String>>,
    show_hidden: Rc<Cell<bool>>,
    view: gtk::ColumnView,
    columns: [gtk::ColumnViewColumn; 4],
    name_items: RefCell<Vec<glib::WeakRef<gtk::ListItem>>>,
    content: gtk::Overlay,
    list_scroll: gtk::ScrolledWindow,
    empty_slot: gtk::Box,
    empty_key: RefCell<String>,
    sidebar: gtk::Box,
    sidebar_width: Cell<i32>,
    layout_queued: Cell<bool>,
    places: Vec<(PathBuf, gtk::Button)>,
    devices: devices::Devices,
    crumbs: gtk::Stack,
    crumb_box: gtk::Box,
    crumb_scroll: gtk::ScrolledWindow,
    path_entry: gtk::Entry,
    path_error: gtk::Revealer,
    path_error_text: gtk::Label,
    filter_entry: gtk::Entry,
    new_folder: gtk::Button,
    status_items: gtk::Label,
    status_selection: gtk::Label,
    status_message: gtk::Label,
    status_free: gtk::Label,
    message_timer: RefCell<Option<glib::SourceId>>,
    prompt: Rc<Prompt>,
    row_menu: gtk::PopoverMenu,
    background_menu: gtk::PopoverMenu,
}

fn menu_item(menu: &gio::Menu, text: &str, action: &str, accel: Option<&str>) {
    let item = gio::MenuItem::new(Some(text), Some(action));
    if let Some(a) = accel {
        item.set_attribute_value("accel", Some(&a.to_variant()));
    }
    menu.append_item(&item);
}

fn popover_menu(model: &gio::Menu) -> gtk::PopoverMenu {
    let m = gtk::PopoverMenu::from_model(Some(model));
    m.set_has_arrow(false);
    m.set_position(gtk::PositionType::Bottom);
    m.set_halign(gtk::Align::Start);
    m
}

impl Files {
    fn new(ctx: &Ctx) -> (Rc<Self>, gtk::Box) {
        let home = home_dir();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let needle = Rc::new(RefCell::new(String::new()));
        let show_hidden = Rc::new(Cell::new(false));
        let filter = gtk::CustomFilter::new(glib::clone!(
            #[strong]
            needle,
            #[strong]
            show_hidden,
            move |obj| {
                let e = entry(obj);
                (show_hidden.get() || !e.hidden) && e.key.contains(needle.borrow().as_str())
            }
        ));
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let sorted = gtk::SortListModel::new(Some(filtered.clone()), None::<gtk::Sorter>);
        let selection = gtk::MultiSelection::new(Some(sorted.clone()));

        let view = gtk::ColumnView::builder()
            .model(&selection)
            .enable_rubberband(true)
            .show_column_separators(false)
            .show_row_separators(false)
            .reorderable(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        let column = |title: &str, key: Column, width: i32| {
            let c = gtk::ColumnViewColumn::new(Some(title), Some(gtk::SignalListItemFactory::new()));
            c.set_resizable(true);
            c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| model::compare(&entry(a), &entry(b), key).into())));
            if width > 0 {
                c.set_fixed_width(width);
            } else {
                c.set_expand(true);
            }
            view.append_column(&c);
            c
        };
        let columns = [
            column("Name", Column::Name, 0),
            column("Size", Column::Size, 80),
            column("Modified", Column::Modified, 128),
            column("Kind", Column::Kind, 112),
        ];
        let order = gtk::MultiSorter::new();
        order.append(gtk::CustomSorter::new(|a, b| model::dirs_first(&entry(a), &entry(b)).into()));
        if let Some(s) = view.sorter() {
            order.append(s);
        }
        sorted.set_sorter(Some(&order));
        view.sort_by_column(Some(&columns[0]), gtk::SortType::Ascending);

        let bar = widgets::toolbar();
        for (icon, tip, action) in [
            (Icon::Back, "Back  Alt+Left", "files.back"),
            (Icon::Forward, "Forward  Alt+Right", "files.forward"),
            (Icon::Up, "Up to the enclosing folder  Alt+Up", "files.up"),
        ] {
            let b = icon_button(icon, tip);
            b.set_action_name(Some(action));
            bar.append(&b);
        }
        let crumb_box = hbox(0);
        crumb_box.set_valign(gtk::Align::Center);
        let crumb_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&crumb_box)
            .hexpand(true)
            .build();
        let path_entry = gtk::Entry::builder().hexpand(true).valign(gtk::Align::Center).build();
        path_entry.update_property(&[gtk::accessible::Property::Label("Location")]);
        let crumbs = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(100)
            .hexpand(true)
            .margin_start(4)
            .margin_end(4)
            .build();
        crumbs.add_named(&crumb_scroll, Some("crumbs"));
        crumbs.add_named(&path_entry, Some("edit"));
        bar.append(&crumbs);
        let filter_entry = gtk::Entry::builder()
            .placeholder_text("Filter")
            .width_chars(12)
            .valign(gtk::Align::Center)
            .tooltip_text("Filter by name  Ctrl+F")
            .build();
        filter_entry.update_property(&[gtk::accessible::Property::Label("Filter by name")]);
        bar.append(&filter_entry);
        let hidden_content = hbox(0);
        hidden_content.set_halign(gtk::Align::Center);
        hidden_content.append(&IconView::decorative(Icon::Eye, 14).widget);
        hidden_content.append(&widgets::console_text("[hidden]", &[]));
        let hidden = gtk::ToggleButton::builder()
            .child(&hidden_content)
            .tooltip_text("Show hidden files  Ctrl+H")
            .css_classes(["mj-icon-button", "flat"])
            .valign(gtk::Align::Center)
            .action_name("files.show-hidden")
            .build();
        hidden.update_property(&[gtk::accessible::Property::Label("Show hidden files")]);
        bar.append(&hidden);
        let new_folder = icon_button(Icon::Plus, "New folder  Ctrl+Shift+N");
        new_folder.set_action_name(Some("files.new-folder"));
        bar.append(&new_folder);

        let path_error_text = label("", &[]);
        path_error_text.set_wrap(true);
        let path_error = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(120)
            .child(&path_error_text)
            .build();
        path_error_text.add_css_class("mj-path-error");

        let sidebar = vbox(1);
        sidebar.add_css_class("mj-sidebar");
        sidebar.append(&widgets::section("Places"));
        let place_list = [
            (Icon::Home, "Home", home.clone()),
            (Icon::Display, "Desktop", home.join("Desktop")),
            (Icon::Document, "Documents", home.join("Documents")),
            (Icon::Download, "Downloads", home.join("Downloads")),
            (Icon::Disk, "File system", PathBuf::from("/")),
            (Icon::Gear, "Mojave config", mojave_core::paths::config_dir()),
        ];
        let places: Vec<(PathBuf, gtk::Button)> = place_list
            .into_iter()
            .filter(|(_, _, p)| p.is_dir())
            .map(|(icon, name, path)| {
                let (b, l) = widgets::nav_button(icon, name);
                b.add_css_class("mj-place");
                b.set_tooltip_text(Some(&path.to_string_lossy()));
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                sidebar.append(&b);
                (path, b)
            })
            .collect();
        let devices = devices::Devices::new();
        sidebar.append(&devices.section);

        let list_scroll = gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).build();

        let empty_slot = vbox(0);
        empty_slot.set_halign(gtk::Align::Center);
        empty_slot.set_valign(gtk::Align::Center);
        empty_slot.set_can_target(false);
        empty_slot.set_visible(false);
        let content = gtk::Overlay::builder().child(&list_scroll).hexpand(true).vexpand(true).build();
        content.add_overlay(&empty_slot);
        let body = hbox(0);
        body.append(&sidebar);
        body.append(&content);

        let status = hbox(12);
        status.add_css_class("mj-statusline");
        let status_items = label("", &["mj-num"]);
        let status_selection = label("", &["mj-num"]);
        let status_message = label("", &[]);
        status_message.set_hexpand(true);
        status_message.set_ellipsize(gtk::pango::EllipsizeMode::End);
        status_message.add_css_class("mj-statusline-message");
        let status_free = label("", &["mj-num"]);
        for l in [&status_items, &status_selection, &status_message, &status_free] {
            status.append(l);
        }

        let root = vbox(0);
        root.add_css_class("mj-files");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&bar);
        root.append(&path_error);
        root.append(&body);
        root.append(&status);

        let row_model = gio::Menu::new();
        menu_item(&row_model, "Open", "files.open", Some("Return"));
        menu_item(&row_model, "Rename…", "files.rename", Some("F2"));
        menu_item(&row_model, "Copy path", "files.copy-path", Some("<Control><Shift>c"));
        let trash_section = gio::Menu::new();
        menu_item(&trash_section, "Move to Trash", "files.trash", Some("Delete"));
        row_model.append_section(None, &trash_section);
        let background_model = gio::Menu::new();
        menu_item(&background_model, "New folder…", "files.new-folder", Some("<Control><Shift>n"));
        menu_item(&background_model, "Copy path", "files.copy-path", Some("<Control><Shift>c"));
        menu_item(&background_model, "Show hidden files", "files.show-hidden", Some("<Control>h"));
        let row_menu = popover_menu(&row_model);
        let background_menu = popover_menu(&background_model);
        let prompt = Prompt::new();
        for p in [row_menu.upcast_ref::<gtk::Popover>(), background_menu.upcast_ref(), &prompt.popover] {
            p.set_parent(&root);
        }

        let files = Rc::new(Self {
            ctx: ctx.clone(),
            home,
            tz: glib::TimeZone::local(),
            actions: gio::SimpleActionGroup::new(),
            root: root.downgrade(),
            cwd: RefCell::default(),
            back: RefCell::default(),
            forward: RefCell::default(),
            generation: Cell::new(0),
            task: RefCell::default(),
            loading: Cell::new(false),
            error: RefCell::default(),
            monitor: RefCell::default(),
            pending: RefCell::default(),
            settle: RefCell::default(),
            select_after: RefCell::default(),
            store,
            filter,
            filtered,
            selection,
            needle,
            show_hidden,
            view,
            columns,
            name_items: RefCell::default(),
            content,
            list_scroll,
            empty_slot,
            empty_key: RefCell::default(),
            sidebar,
            sidebar_width: Cell::new(0),
            layout_queued: Cell::new(false),
            places,
            devices,
            crumbs,
            crumb_box,
            crumb_scroll,
            path_entry,
            path_error,
            path_error_text,
            filter_entry,
            new_folder,
            status_items,
            status_selection,
            status_message,
            status_free,
            message_timer: RefCell::default(),
            prompt,
            row_menu,
            background_menu,
        });
        (files, root)
    }

    fn wire(self: &Rc<Self>, root: &gtk::Box) {
        let owner = self.clone();
        root.connect_destroy(move |_| owner.stop());

        self.wire_actions(root);
        self.wire_columns();
        self.wire_toolbar();
        self.wire_layout();
        self.wire_devices();

        for (path, b) in &self.places {
            let path = path.clone();
            b.connect_clicked(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.go(path.clone())
            ));
        }
        self.view.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, pos| this.activate(pos)
        ));
        self.filtered.connect_items_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, _, _, _| this.update_state()
        ));
        self.selection.connect_selection_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, _, _| this.update_selection()
        ));

        self.selection.connect_items_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, _, _, _| this.update_selection()
        ));

        let background = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        background.connect_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |g, _, x, y| {
                g.set_state(gtk::EventSequenceState::Claimed);
                this.selection.unselect_all();
                if let Some(w) = g.widget() {
                    this.popup(&this.background_menu, &w, x, y);
                }
            }
        ));
        self.content.add_controller(background);

        for p in [self.row_menu.upcast_ref::<gtk::Popover>(), self.background_menu.upcast_ref(), &self.prompt.popover] {
            p.connect_closed(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| {
                    glib::idle_add_local_once(glib::clone!(
                        #[weak]
                        this,
                        move || {
                            if !this.prompt.popover.is_visible() {
                                this.claim_focus(true);
                            }
                        }
                    ));
                }
            ));
        }

        let view_keys = gtk::ShortcutController::new();
        for (trigger, action) in [("Delete|KP_Delete", "files.trash"), ("BackSpace", "files.up")] {
            view_keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        self.content.add_controller(view_keys);

        let keys = gtk::ShortcutController::new();
        for (trigger, action) in [
            ("<Control>l", "files.edit-path"),
            ("<Control>f", "files.find"),
            ("<Control>h", "files.show-hidden"),
            ("<Control><Shift>n", "files.new-folder"),
            ("F2", "files.rename"),
            ("<Control><Shift>c", "files.copy-path"),
            ("Menu|<Shift>F10", "files.menu"),
            ("<Alt>Left", "files.back"),
            ("<Alt>Right", "files.forward"),
            ("<Alt>Up", "files.up"),
            ("F5|<Control>r", "files.reload"),
        ] {
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        root.add_controller(keys);

        root.connect_map(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.view.grab_focus();
            }
        ));
    }

    fn wire_actions(self: &Rc<Self>, root: &gtk::Box) {
        let simple: [(&str, Handler); 12] = [
            ("open", Files::open_selected),
            ("rename", Files::rename_selected),
            ("trash", Files::trash_selected),
            ("copy-path", Files::copy_path),
            ("back", Files::go_back),
            ("forward", Files::go_forward),
            ("up", Files::go_up),
            ("reload", Files::reload),
            ("new-folder", Files::new_folder),
            ("edit-path", Files::edit_path),
            ("menu", Files::menu_for_selection),
            ("find", |this| {
                this.filter_entry.grab_focus();
            }),
        ];
        for (name, f) in simple {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _| f(&this)
            ));
            self.actions.add_action(&a);
        }
        let hidden = gio::SimpleAction::new_stateful("show-hidden", None, &false.to_variant());
        hidden.connect_change_state(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |a, v| {
                let Some(show) = v.and_then(bool::from_variant) else { return };
                a.set_state(&show.to_variant());
                this.show_hidden.set(show);
                this.filter.changed(if show { gtk::FilterChange::LessStrict } else { gtk::FilterChange::MoreStrict });
            }
        ));
        self.actions.add_action(&hidden);
        root.insert_action_group("files", Some(&self.actions));
    }

    fn action(&self, name: &str) -> gio::SimpleAction {
        self.actions.lookup_action(name).and_downcast().expect("registered action")
    }

    fn wire_columns(self: &Rc<Self>) {
        let keys = [Column::Name, Column::Size, Column::Modified, Column::Kind];
        for (col, key) in self.columns.iter().zip(keys) {
            let factory = col.factory().and_downcast::<gtk::SignalListItemFactory>().expect("signal factory");
            factory.connect_setup(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, obj| {
                    let li = obj.downcast_ref::<gtk::ListItem>().expect("list item");
                    this.setup_cell(li, key);
                }
            ));
        }
    }

    fn setup_cell(self: &Rc<Self>, li: &gtk::ListItem, key: Column) {
        let cell = hbox(6);
        cell.add_css_class("mj-cell");
        let text = label("", &[]);
        text.set_hexpand(true);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let icon = (key == Column::Name).then(|| {
            let v = IconView::decorative(Icon::File, 14);
            cell.append(&v.widget);
            v
        });
        let name = (key == Column::Name).then(|| {
            let name: Rc<RefCell<(String, bool)>> = Rc::default();
            let n = name.clone();
            widgets::follow_style(&text, move |t, s| {
                let (display, is_dir) = &*n.borrow();
                show_name(t, display, *is_dir, s);
            });
            name
        });
        match key {
            Column::Name => {
                let mut items = self.name_items.borrow_mut();
                items.retain(|w| w.upgrade().is_some());
                items.push(li.downgrade());
            }
            Column::Size => {
                text.set_xalign(1.0);
                text.add_css_class("mj-num");
                text.add_css_class("mj-dim");
            }
            Column::Modified => {
                text.add_css_class("mj-num");
                text.add_css_class("mj-dim");
            }
            Column::Kind => text.add_css_class("mj-dim"),
        }
        cell.append(&text);
        li.set_child(Some(&cell));

        let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        menu.connect_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            li,
            move |g, _, x, y| {
                g.set_state(gtk::EventSequenceState::Claimed);
                let pos = li.position();
                if pos == gtk::INVALID_LIST_POSITION {
                    return;
                }
                if !this.selection.is_selected(pos) {
                    this.selection.select_item(pos, true);
                }
                if let Some(w) = g.widget() {
                    this.popup(&this.row_menu, &w, x, y);
                }
            }
        ));
        cell.add_controller(menu);

        li.connect_item_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |li| {
                let Some(obj) = li.item().and_downcast::<glib::BoxedAnyObject>() else { return };
                let e = obj.borrow::<Entry>();
                match key {
                    Column::Name => {
                        if let Some(i) = &icon {
                            i.set(e.icon);
                        }
                        if let Some(n) = &name {
                            *n.borrow_mut() = (e.display.clone(), e.is_dir);
                        }
                        show_name(&text, &e.display, e.is_dir, widgets::current_style());
                        if e.hidden { text.add_css_class("mj-dim") } else { text.remove_css_class("mj-dim") }
                    }
                    Column::Size => {
                        text.set_text(&model::size_text(&e));
                        if e.is_dir && e.count.get() == Count::Unknown {
                            this.count(li, &obj, &text);
                        }
                    }
                    Column::Modified => text.set_text(&model::stamp(e.modified, &this.tz)),
                    Column::Kind => text.set_text(&e.kind),
                }
            }
        ));
    }

    fn count(&self, li: &gtk::ListItem, obj: &glib::BoxedAnyObject, text: &gtk::Label) {
        let e = obj.borrow::<Entry>();
        e.count.set(Count::Loading);
        let path = self.cwd.borrow().join(&e.name);
        let (li, obj, text) = (li.downgrade(), obj.clone(), text.downgrade());
        glib::spawn_future_local(async move {
            let n = gio::spawn_blocking(move || std::fs::read_dir(path).map(Iterator::count).ok()).await.ok().flatten();
            let e = obj.borrow::<Entry>();
            e.count.set(n.map_or(Count::Unreadable, |n| Count::Items(u32::try_from(n).unwrap_or(u32::MAX))));
            if let (Some(li), Some(text)) = (li.upgrade(), text.upgrade())
                && li.item().as_ref() == Some(obj.upcast_ref())
            {
                text.set_text(&model::size_text(&e));
            }
        });
    }

    fn wire_toolbar(self: &Rc<Self>) {
        let adj = self.crumb_scroll.hadjustment();
        let to_end = |a: &gtk::Adjustment| {
            let a = a.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(a) = a.upgrade() {
                    a.set_value(a.upper() - a.page_size());
                }
            });
        };
        adj.connect_upper_notify(to_end);
        adj.connect_page_size_notify(to_end);

        self.path_entry.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |e| this.submit_path(&e.text())
        ));
        self.path_entry.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.path_error.set_reveal_child(false)
        ));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    this.end_edit();
                    this.view.grab_focus();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.path_entry.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.end_edit()
        ));
        self.path_entry.add_controller(focus);

        self.filter_entry.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |e| {
                let next = e.text().to_lowercase();
                let change = {
                    let prev = this.needle.borrow();
                    if next.contains(prev.as_str()) {
                        gtk::FilterChange::MoreStrict
                    } else if prev.contains(next.as_str()) {
                        gtk::FilterChange::LessStrict
                    } else {
                        gtk::FilterChange::Different
                    }
                };
                *this.needle.borrow_mut() = next;
                this.filter.changed(change);
                this.update_state();
            }
        ));
        self.filter_entry.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                if this.selection.n_items() > 0 {
                    this.view.scroll_to(0, None, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
                }
            }
        ));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| match key {
                gdk::Key::Escape if !this.filter_entry.text().is_empty() => {
                    this.filter_entry.set_text("");
                    glib::Propagation::Stop
                }
                gdk::Key::Escape | gdk::Key::Down => {
                    this.view.grab_focus();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        ));
        self.filter_entry.add_controller(keys);
    }

    fn wire_layout(self: &Rc<Self>) {
        self.list_scroll.hadjustment().connect_page_size_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                if this.layout_queued.replace(true) {
                    return;
                }

                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    this,
                    move || this.apply_layout()
                ));
            }
        ));
    }

    fn apply_layout(&self) {
        self.layout_queued.set(false);
        if self.sidebar.is_visible() {
            self.sidebar_width.set(self.sidebar.width());
        }
        let sidebar = if self.sidebar.is_visible() { self.sidebar.width() } else { self.sidebar_width.get() };
        let total =
            self.list_scroll.hadjustment().page_size() as i32 + if self.sidebar.is_visible() { sidebar } else { 0 };
        let show_sidebar = total >= 600;
        let list = total - if show_sidebar { sidebar } else { 0 };
        let set = |w: &gtk::ColumnViewColumn, v: bool| {
            if w.is_visible() != v {
                w.set_visible(v);
            }
        };
        if self.sidebar.is_visible() != show_sidebar {
            self.sidebar.set_visible(show_sidebar);
        }
        set(&self.columns[3], list >= 480);
        set(&self.columns[2], list >= 340);
    }

    fn stop(&self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        if let Some(m) = self.monitor.take() {
            m.cancel();
        }
        if let Some(s) = self.settle.take() {
            s.remove();
        }
        self.pending.borrow_mut().clear();
    }

    fn load(self: &Rc<Self>, dir: PathBuf) {
        self.stop();
        let generation = self.generation.get() + 1;
        self.generation.set(generation);

        let prev = self.cwd.replace(dir.clone());
        if prev.parent() == Some(dir.as_path()) {
            *self.select_after.borrow_mut() = prev.file_name().map(OsStr::to_os_string);
        }
        *self.error.borrow_mut() = None;
        self.loading.set(true);
        self.store.remove_all();
        if !self.filter_entry.text().is_empty() {
            self.filter_entry.set_text("");
        }
        self.path_error.set_reveal_child(false);
        self.status_free.set_text("");
        self.show_crumbs();
        self.update_nav();
        self.update_state();
        self.refresh_free();

        let store = self.store.clone();
        let this = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            let file = gio::File::for_path(&dir);
            let result = list(&file, &store).await;
            let Some(this) = this.upgrade() else { return };
            this.loading.set(false);
            match result {
                Ok(()) => this.watch(&file),
                Err(e) => *this.error.borrow_mut() = Some(e),
            }
            this.task.take();
            this.update_state();
            if this.devices.holds(&dir) {
                this.refresh_devices();
            }
            if let Some(name) = this.select_after.take() {
                this.select_name(&name);
            }
            this.claim_focus(true);
        });
        *self.task.borrow_mut() = Some(task);
    }

    fn claim_focus(&self, settle: bool) {
        let Some(root) = self.root.upgrade() else { return };
        let grab = match root.root().and_then(|r| r.focus()) {
            None => true,
            Some(f) if !f.is_ancestor(&root) => false,
            Some(f) if !f.is_mapped() => true,
            Some(f) => settle && !f.is_ancestor(&self.filter_entry) && !f.is_ancestor(&self.path_entry),
        };
        if grab {
            self.view.grab_focus();
        }
    }

    fn reload(self: &Rc<Self>) {
        let dir = self.cwd.borrow().clone();
        self.load(dir);
    }

    fn go(self: &Rc<Self>, dir: PathBuf) {
        let prev = self.cwd.borrow().clone();
        if prev == dir {
            self.show_crumbs();
            return;
        }
        self.back.borrow_mut().push(prev);
        self.forward.borrow_mut().clear();
        self.load(dir);
    }

    fn go_back(self: &Rc<Self>) {
        let Some(dir) = self.back.borrow_mut().pop() else { return };
        self.forward.borrow_mut().push(self.cwd.borrow().clone());
        self.load(dir);
    }

    fn go_forward(self: &Rc<Self>) {
        let Some(dir) = self.forward.borrow_mut().pop() else { return };
        self.back.borrow_mut().push(self.cwd.borrow().clone());
        self.load(dir);
    }

    fn go_up(self: &Rc<Self>) {
        let parent = self.cwd.borrow().parent().map(PathBuf::from);
        if let Some(dir) = parent {
            self.go(dir);
        }
    }

    fn update_nav(&self) {
        let cwd = self.cwd.borrow();
        self.action("back").set_enabled(!self.back.borrow().is_empty());
        self.action("forward").set_enabled(!self.forward.borrow().is_empty());
        self.action("up").set_enabled(cwd.parent().is_some());
        for (path, b) in self.places.iter().chain(self.devices.rows.borrow().iter()) {
            if *path == *cwd { b.add_css_class("mj-current") } else { b.remove_css_class("mj-current") }
        }
    }

    fn show_crumbs(self: &Rc<Self>) {
        while let Some(c) = self.crumb_box.first_child() {
            self.crumb_box.remove(&c);
        }
        let list = model::crumbs(&self.cwd.borrow(), &self.home);
        let last = list.len() - 1;
        for (i, (name, path)) in list.into_iter().enumerate() {
            if i > 0 {
                let sep = icons::icon(Icon::ChevronRight, 10);
                sep.add_css_class("mj-crumb-sep");
                self.crumb_box.append(&sep);
            }
            let b = gtk::Button::with_label(&name);
            b.add_css_class("flat");
            b.add_css_class("mj-crumb");
            if i == last {
                b.add_css_class("mj-current");
                b.set_tooltip_text(Some("Edit path  Ctrl+L"));
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = this)]
                    self,
                    move |_| this.edit_path()
                ));
            } else {
                b.set_tooltip_text(Some(&path.to_string_lossy()));
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = this)]
                    self,
                    move |_| this.go(path.clone())
                ));
            }
            self.crumb_box.append(&b);
        }
        self.crumbs.set_visible_child_name("crumbs");
    }

    fn edit_path(self: &Rc<Self>) {
        self.path_entry.set_text(&self.cwd.borrow().to_string_lossy());
        self.crumbs.set_visible_child_name("edit");
        self.path_entry.grab_focus();
        self.path_entry.select_region(0, -1);
    }

    fn end_edit(&self) {
        self.path_error.set_reveal_child(false);
        self.crumbs.set_visible_child_name("crumbs");
    }

    fn submit_path(self: &Rc<Self>, text: &str) {
        let target = model::resolve(text, &self.cwd.borrow(), &self.home);
        let file = gio::File::for_path(&target);
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let info = file
                    .query_info_future("standard::type", gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT)
                    .await;
                let shown = target.display();
                let problem = match info {
                    Ok(i) if i.file_type() == gio::FileType::Directory => None,
                    Ok(_) => Some(format!("Not a folder: {shown}")),
                    Err(e) if e.matches(gio::IOErrorEnum::NotFound) => Some(format!("No such folder: {shown}")),
                    Err(e) if e.matches(gio::IOErrorEnum::PermissionDenied) => {
                        Some(format!("Permission denied: {shown}"))
                    }
                    Err(e) => Some(e.message().to_string()),
                };
                match problem {
                    None => {
                        this.go(target);
                        this.view.grab_focus();
                    }
                    Some(msg) => {
                        this.path_error_text.set_text(&format!("{msg}. Check the path, or press Esc to cancel."));
                        this.path_error.set_reveal_child(true);
                    }
                }
            }
        ));
    }

    fn watch(self: &Rc<Self>, dir: &gio::File) {
        let monitor = match dir.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>) {
            Ok(m) => m,
            Err(e) => {
                self.say(&format!("Not watching this folder for changes: {}", e.message()));
                return;
            }
        };
        let dir = dir.clone();
        monitor.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, file, other, event| {
                use gio::FileMonitorEvent as E;
                if file.equal(&dir) {
                    if matches!(event, E::Deleted | E::MovedOut | E::Renamed | E::Unmounted) {
                        this.reload();
                    }
                    return;
                }
                for f in std::iter::once(file).chain(other) {
                    if f.parent().is_some_and(|p| p.equal(&dir))
                        && let Some(name) = f.basename()
                    {
                        this.touch(name.into_os_string());
                    }
                }
            }
        ));
        *self.monitor.borrow_mut() = Some(monitor);
    }

    fn touch(self: &Rc<Self>, name: OsString) {
        self.pending.borrow_mut().insert(name);
        if self.settle.borrow().is_some() {
            return;
        }
        let id = glib::timeout_add_local_once(
            SETTLE,
            glib::clone!(
                #[weak(rename_to = this)]
                self,
                move || {
                    this.settle.take();
                    this.settle_changes();
                }
            ),
        );
        *self.settle.borrow_mut() = Some(id);
    }

    fn settle_changes(self: &Rc<Self>) {
        let names: Vec<OsString> = self.pending.borrow_mut().drain().collect();
        if names.len() > RELIST_AFTER {
            self.reload();
            return;
        }
        let generation = self.generation.get();
        let dir = self.cwd.borrow().clone();
        for name in names {
            let file = gio::File::for_path(dir.join(&name));
            glib::spawn_future_local(glib::clone!(
                #[weak(rename_to = this)]
                self,
                async move {
                    let info =
                        file.query_info_future(ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT).await;
                    if this.generation.get() != generation {
                        return;
                    }
                    match info {
                        Ok(info) => this.upsert(Entry::from_info(&info)),
                        Err(e) if e.matches(gio::IOErrorEnum::NotFound) => this.remove(&name),
                        Err(_) => {}
                    }
                }
            ));
        }
        self.refresh_free();
    }

    fn find(&self, name: &OsStr) -> Option<u32> {
        (0..self.store.n_items()).find(|&i| self.store.item(i).is_some_and(|o| entry(&o).name == name))
    }

    fn upsert(&self, e: Entry) {
        let name = e.name.clone();
        let obj = glib::BoxedAnyObject::new(e);
        match self.find(&name) {
            Some(i) => self.store.splice(i, 1, &[obj]),
            None => self.store.append(&obj),
        }
        let wanted = self.select_after.borrow().as_ref() == Some(&name);
        if wanted {
            self.select_after.take();
            self.select_name(&name);
        }
    }

    fn remove(&self, name: &OsStr) {
        if let Some(i) = self.find(name) {
            self.store.remove(i);
        }
    }

    fn select_name(&self, name: &OsStr) {
        let pos =
            (0..self.selection.n_items()).find(|&i| self.selection.item(i).is_some_and(|o| entry(&o).name == name));
        if let Some(pos) = pos {
            self.view.scroll_to(pos, None, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT, None);
        }
    }

    fn update_state(&self) {
        let visible = self.filtered.n_items();
        let total = self.store.n_items();
        let needle = self.needle.borrow();
        let error = self.error.borrow();
        let page: Option<(Icon, String, String)> = if let Some(e) = error.as_ref() {
            Some(if e.matches(gio::IOErrorEnum::PermissionDenied) {
                (
                    Icon::Lock,
                    "No permission to open this folder".into(),
                    "Ask its owner for read access, or go back with Alt+Left.".into(),
                )
            } else if self.devices.holds(&self.cwd.borrow()) {
                (
                    Icon::Disk,
                    "Can't open this device".into(),
                    format!(
                        "It may have been pulled out, or its filesystem needs a driver: exFAT needs \
                         fusefs-exfat, NTFS fusefs-ntfs. {}",
                        e.message()
                    ),
                )
            } else if e.matches(gio::IOErrorEnum::NotFound) {
                (
                    Icon::Warning,
                    "This folder doesn't exist".into(),
                    "It was moved or deleted. Go up with Alt+Up.".into(),
                )
            } else if e.matches(gio::IOErrorEnum::NotDirectory) {
                (Icon::Warning, "Not a folder".into(), "Open its enclosing folder with Alt+Up.".into())
            } else {
                (Icon::Warning, "Can't read this folder".into(), e.message().to_string())
            })
        } else if visible > 0 || self.loading.get() {
            None
        } else if total == 0 {
            Some((Icon::Folder, "This folder is empty".into(), "Create a folder with Ctrl+Shift+N.".into()))
        } else if !needle.is_empty() {
            Some((Icon::Search, format!("Nothing matches “{needle}”"), "Press Esc in the filter to clear it.".into()))
        } else {
            Some((Icon::Eye, "Only hidden files here".into(), "Show them with Ctrl+H.".into()))
        };
        match page {
            None => self.empty_slot.set_visible(false),
            Some((icon, title, hint)) => {
                let key = format!("{title}\n{hint}");
                if *self.empty_key.borrow() != key {
                    if let Some(c) = self.empty_slot.first_child() {
                        self.empty_slot.remove(&c);
                    }
                    self.empty_slot.append(&empty_state(icon, &title, &hint));
                    *self.empty_key.borrow_mut() = key;
                }
                self.empty_slot.set_visible(true);
            }
        }
        self.claim_focus(false);
        let text = if error.is_some() {
            String::new()
        } else if self.loading.get() {
            format!("Reading… {visible}")
        } else if needle.is_empty() {
            items(visible, "item", "items")
        } else {
            items(visible, "match", "matches")
        };
        self.status_items.set_text(&text);
    }

    fn selected(&self) -> Vec<glib::BoxedAnyObject> {
        let set = self.selection.selection();
        let Some((iter, first)) = gtk::BitsetIter::init_first(&set) else { return Vec::new() };
        std::iter::once(first).chain(iter).filter_map(|p| self.selection.item(p).and_downcast()).collect()
    }

    fn update_selection(&self) {
        let selected = self.selected();
        let n = selected.len() as u32;
        let bytes: u64 = selected.iter().map(|o| o.borrow::<Entry>()).filter(|e| !e.is_dir).map(|e| e.size).sum();
        let text = match n {
            0 => String::new(),
            _ if bytes > 0 => format!("{n} selected · {}", format::bytes(bytes)),
            _ => format!("{n} selected"),
        };
        self.status_selection.set_text(&text);
        self.status_selection.set_visible(n > 0);
        self.action("open").set_enabled(n > 0);
        self.action("trash").set_enabled(n > 0);
        self.action("rename").set_enabled(n == 1);
    }

    fn refresh_free(self: &Rc<Self>) {
        let generation = self.generation.get();
        let file = gio::File::for_path(&*self.cwd.borrow());
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let info = file.query_filesystem_info_future("filesystem::free", glib::Priority::LOW).await;
                if this.generation.get() == generation {
                    let text = match info {
                        Ok(i) if i.has_attribute("filesystem::free") => {
                            format!("{} free", format::bytes(i.attribute_uint64("filesystem::free")))
                        }
                        _ => String::new(),
                    };
                    this.status_free.set_text(&text);
                }
            }
        ));
    }

    fn say(self: &Rc<Self>, message: &str) {
        self.status_message.set_text(message);
        self.status_message.set_tooltip_text(Some(message));
        if let Some(t) = self.message_timer.take() {
            t.remove();
        }
        let id = glib::timeout_add_local_once(
            Duration::from_secs(8),
            glib::clone!(
                #[weak(rename_to = this)]
                self,
                move || {
                    this.message_timer.take();
                    this.status_message.set_text("");
                    this.status_message.set_tooltip_text(None);
                }
            ),
        );
        *self.message_timer.borrow_mut() = Some(id);
    }

    fn popup(&self, menu: &gtk::PopoverMenu, from: &gtk::Widget, x: f64, y: f64) {
        let Some(root) = self.root.upgrade() else { return };
        let Some(p) = from.compute_point(&root, &graphene::Point::new(x as f32, y as f32)) else { return };
        menu.set_pointing_to(Some(&gdk::Rectangle::new(p.x() as i32, p.y() as i32, 1, 1)));
        menu.popup();
    }

    fn path_of(&self, e: &Entry) -> PathBuf {
        self.cwd.borrow().join(&e.name)
    }

    fn activate(self: &Rc<Self>, pos: u32) {
        let Some(obj) = self.selection.item(pos) else { return };
        let (is_dir, path) = {
            let e = entry(&obj);
            (e.is_dir, self.path_of(&e))
        };
        if is_dir { self.go(path) } else { self.open_file(path) }
    }

    fn open_selected(self: &Rc<Self>) {
        let selected = self.selected();
        if let [only] = selected.as_slice() {
            let (is_dir, path) = {
                let e = only.borrow::<Entry>();
                (e.is_dir, self.path_of(&e))
            };
            if is_dir {
                self.go(path);
                return;
            }
        }
        let files: Vec<PathBuf> =
            selected.iter().map(|o| o.borrow::<Entry>()).filter(|e| !e.is_dir).map(|e| self.path_of(&e)).collect();
        for path in files {
            self.open_file(path);
        }
    }

    fn open_file(self: &Rc<Self>, path: PathBuf) {
        let apps = self.ctx.platform.apps.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let result = gio::spawn_blocking(move || apps.open(&path).map_err(|e| e.to_string())).await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => this.say(&format!("Can't open “{name}”: {e}")),
                    Err(_) => this.say(&format!("Can't open “{name}”: the opener crashed")),
                }
            }
        ));
    }

    fn row_rect(&self, obj: &glib::Object) -> gdk::Rectangle {
        let root = self.root.upgrade();
        let found = self.name_items.borrow().iter().filter_map(glib::WeakRef::upgrade).find_map(|li| {
            if li.item().as_ref() != Some(obj) {
                return None;
            }
            let child = li.child().filter(WidgetExt::is_mapped)?;
            child.compute_bounds(root.as_ref()?)
        });
        let r = found.or_else(|| self.list_scroll.compute_bounds(root.as_ref()?));
        r.map_or_else(
            || gdk::Rectangle::new(0, 0, 1, 1),
            |r| {
                gdk::Rectangle::new(
                    r.x() as i32 + 24,
                    r.y() as i32,
                    (r.width() as i32 - 24).clamp(1, 240),
                    r.height() as i32,
                )
            },
        )
    }

    fn rename_selected(self: &Rc<Self>) {
        let set = self.selection.selection();
        if set.size() != 1 {
            return;
        }
        let pos = set.minimum();
        let Some(obj) = self.selection.item(pos) else { return };
        self.view.scroll_to(pos, None, gtk::ListScrollFlags::FOCUS, None);

        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move || {
                let (old, display, is_dir) = {
                    let e = entry(&obj);
                    (e.name.clone(), e.display.clone(), e.is_dir)
                };
                let stem = match display.rsplit_once('.') {
                    Some((stem, _)) if !is_dir && !stem.is_empty() => stem.chars().count(),
                    _ => display.chars().count(),
                };
                let rect = this.row_rect(&obj);
                let submit = glib::clone!(
                    #[weak]
                    this,
                    move |text: &str| this.rename(&old, text)
                );
                this.prompt.ask(rect, &format!("Rename “{display}”"), "Rename", &display, stem, Rc::new(submit));
            }
        ));
    }

    fn rename(self: &Rc<Self>, old: &OsStr, text: &str) {
        let name = match model::validate_name(text) {
            Ok(n) => n.to_string(),
            Err(m) => return self.prompt.fail(m),
        };
        if OsStr::new(&name) == old {
            self.prompt.close();
            return;
        }
        if self.find(OsStr::new(&name)).is_some() {
            return self.prompt.fail(&format!("“{name}” already exists here."));
        }
        let generation = self.generation.get();
        let file = gio::File::for_path(self.cwd.borrow().join(old));
        let old = old.to_os_string();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                match file.set_display_name_future(&name, glib::Priority::DEFAULT).await {
                    Ok(_) => {
                        this.prompt.close();
                        if this.generation.get() == generation {
                            *this.select_after.borrow_mut() = Some(name.clone().into());
                            this.touch(old);
                            this.touch(name.into());
                        }
                    }
                    Err(e) => this.prompt.fail(e.message()),
                }
            }
        ));
    }

    fn new_folder(self: &Rc<Self>) {
        let name = model::unique_name("New folder", |n| self.find(OsStr::new(n)).is_some());
        let root = self.root.upgrade();
        let rect = root.and_then(|r| self.new_folder.compute_bounds(&r)).map_or_else(
            || gdk::Rectangle::new(0, 0, 1, 1),
            |r| gdk::Rectangle::new(r.x() as i32, r.y() as i32, r.width() as i32, r.height() as i32),
        );
        let submit = glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |text: &str| this.create_folder(text)
        );
        self.prompt.ask(rect, "New folder", "Create", &name, name.chars().count(), Rc::new(submit));
    }

    fn create_folder(self: &Rc<Self>, text: &str) {
        let name = match model::validate_name(text) {
            Ok(n) => n.to_string(),
            Err(m) => return self.prompt.fail(m),
        };
        if self.find(OsStr::new(&name)).is_some() {
            return self.prompt.fail(&format!("“{name}” already exists here."));
        }
        let generation = self.generation.get();
        let file = gio::File::for_path(self.cwd.borrow().join(&name));
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                match file.make_directory_future(glib::Priority::DEFAULT).await {
                    Ok(()) => {
                        this.prompt.close();
                        if this.generation.get() == generation {
                            *this.select_after.borrow_mut() = Some(name.clone().into());
                            this.touch(name.into());
                        }
                    }
                    Err(e) => this.prompt.fail(e.message()),
                }
            }
        ));
    }

    fn trash_selected(self: &Rc<Self>) {
        let names: Vec<OsString> = self.selected().iter().map(|o| o.borrow::<Entry>().name.clone()).collect();
        if names.is_empty() {
            return;
        }
        let generation = self.generation.get();
        let dir = self.cwd.borrow().clone();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let mut moved = 0;
                let mut failed = Vec::new();
                for name in names {
                    match gio::File::for_path(dir.join(&name)).trash_future(glib::Priority::DEFAULT).await {
                        Ok(()) => moved += 1,
                        Err(e) => failed.push((name.clone(), e)),
                    }
                    if this.generation.get() == generation {
                        this.touch(name);
                    }
                }
                let message = match failed.as_slice() {
                    [] => items(moved, "item", "items") + " moved to Trash",
                    [(name, e), rest @ ..] => {
                        let more =
                            if rest.is_empty() { String::new() } else { format!(" ({} more failed)", rest.len()) };
                        format!("Couldn't move “{}” to Trash: {}{more}", name.to_string_lossy(), e.message())
                    }
                };
                this.say(&message);
            }
        ));
    }

    fn menu_for_selection(self: &Rc<Self>) {
        match self.selected().first() {
            Some(obj) => {
                self.row_menu.set_pointing_to(Some(&self.row_rect(obj.upcast_ref())));
                self.row_menu.popup();
            }
            None => {
                let r = self.root.upgrade().and_then(|r| self.list_scroll.compute_bounds(&r));
                let (x, y) = r.map_or((0, 0), |r| (r.x() as i32 + 24, r.y() as i32 + 24));
                self.background_menu.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
                self.background_menu.popup();
            }
        }
    }

    fn copy_path(self: &Rc<Self>) {
        let selected = self.selected();
        let paths: Vec<String> = if selected.is_empty() {
            vec![self.cwd.borrow().to_string_lossy().into_owned()]
        } else {
            selected.iter().map(|o| self.path_of(&o.borrow::<Entry>()).to_string_lossy().into_owned()).collect()
        };
        self.view.clipboard().set_text(&paths.join("\n"));
        self.say(&if paths.len() == 1 {
            format!("Copied {}", paths[0])
        } else {
            format!("Copied {} paths", paths.len())
        });
    }
}

async fn list(file: &gio::File, store: &gio::ListStore) -> Result<(), glib::Error> {
    let children =
        file.enumerate_children_future(ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT).await?;
    let mut batch = 128;
    loop {
        let infos = children.next_files_future(batch, glib::Priority::DEFAULT).await?;
        if infos.is_empty() {
            return Ok(());
        }
        let entries: Vec<glib::BoxedAnyObject> =
            infos.iter().map(|i| glib::BoxedAnyObject::new(Entry::from_info(i))).collect();
        store.extend_from_slice(&entries);
        batch = (batch * 2).min(4096);
    }
}
