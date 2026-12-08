use gtk::prelude::*;
use mojave_ui::standalone;

fn main() -> gtk::glib::ExitCode {
    standalone::run(mojave_notify::APP, |ctx| {
        let overlay = gtk::Overlay::builder().child(&mojave_notify::history(ctx)).build();
        let popups = mojave_notify::popups(ctx);
        popups.set_margin_top(38);
        popups.set_margin_end(8);
        overlay.add_overlay(&popups);
        overlay.upcast()
    })
}
