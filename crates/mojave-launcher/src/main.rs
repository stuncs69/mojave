use mojave_ui::gtk::{self, glib, prelude::*};
use mojave_ui::standalone;

fn main() -> glib::ExitCode {
    let query = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    standalone::run(mojave_launcher::APP, move |ctx| {
        let launcher = mojave_launcher::build(ctx);
        let widget = launcher.widget.clone();
        let w = widget.downgrade();
        launcher.connect_done(move || {
            if let Some(window) = w.upgrade().and_then(|w| w.root()).and_downcast::<gtk::Window>() {
                window.close();
            }
        });
        let query = query.clone();
        widget.connect_map(move |_| {
            launcher.reset_and_focus();
            launcher.set_query(&query);
        });
        widget
    })
}
