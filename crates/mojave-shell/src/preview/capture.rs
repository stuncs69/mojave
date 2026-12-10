use gtk::prelude::*;
use gtk::{gdk, graphene};

pub fn save_png(window: &gtk::Window, popovers: &[gtk::Popover], path: &str) -> Result<(), String> {
    let (w, h) = (window.width(), window.height());
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(window)).snapshot(&snap, f64::from(w), f64::from(h));
    for pop in popovers.iter().filter(|p| p.is_mapped()) {
        let Some(parent) = pop.parent() else { continue };
        let Some(bounds) = parent.compute_bounds(window) else { continue };
        let anchor = match pop.pointing_to() {
            (true, r) => graphene::Rect::new(
                bounds.x() + r.x() as f32,
                bounds.y() + r.y() as f32,
                r.width() as f32,
                r.height() as f32,
            ),
            _ => bounds,
        };
        let (pw, ph) = (pop.width(), pop.height());
        let (dx, dy) = pop.offset();
        let contents = pop
            .first_child()
            .and_then(|c| c.compute_bounds(pop))
            .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, pw as f32, ph as f32));

        let x = anchor.x() + anchor.width() / 2.0 - contents.x() - contents.width() / 2.0 + dx as f32;
        let x = x.clamp(-contents.x(), (w as f32 - contents.x() - contents.width()).max(-contents.x()));
        let y = anchor.y() + anchor.height() + dy as f32 - contents.y();
        snap.save();
        snap.translate(&graphene::Point::new(x, y));
        gtk::WidgetPaintable::new(Some(pop)).snapshot(&snap, f64::from(pw), f64::from(ph));
        snap.restore();
    }
    let node = snap.to_node().ok_or("nothing rendered")?;
    let renderer = window.renderer().ok_or("window has no renderer")?;
    let texture: gdk::Texture =
        renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
    texture.save_to_png(path).map_err(|e| e.to_string())
}
