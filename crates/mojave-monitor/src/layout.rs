use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

const METRICS_MIN: i32 = 340;
const METRICS_MAX: i32 = 480;

const PROCS_MIN: i32 = 440;

pub(crate) fn columns(width: i32) -> Option<i32> {
    let metrics = ((width as f32 * 0.42) as i32).clamp(METRICS_MIN, METRICS_MAX);
    (width - metrics > PROCS_MIN).then_some(metrics)
}

pub(crate) fn stacked_height(height: i32, natural: i32) -> i32 {
    natural.min(height * 11 / 20).max(0)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Split;

    #[glib::object_subclass]
    impl ObjectSubclass for Split {
        const NAME: &'static str = "MojaveMonitorSplit";
        type Type = super::Split;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Split {}

    impl LayoutManagerImpl for Split {
        fn request_mode(&self, _widget: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, widget: &gtk::Widget, o: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let mut min = 0;
            let mut child = widget.first_child();
            while let Some(c) = child {
                let m = c.measure(o, -1).0;
                min = if o == gtk::Orientation::Horizontal { min.max(m) } else { min + m };
                child = c.next_sibling();
            }
            (min, min, -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            let Some(metrics) = widget.first_child() else { return };
            let Some(sep) = metrics.next_sibling() else { return };
            let Some(procs) = sep.next_sibling() else { return };

            let metrics_min = metrics.measure(gtk::Orientation::Horizontal, -1).0;
            for c in [&sep, &procs] {
                let _ = c.measure(gtk::Orientation::Horizontal, -1);
                let _ = c.measure(gtk::Orientation::Vertical, -1);
            }
            let place = |c: &gtk::Widget, x, y, w, h| c.size_allocate(&gtk::Allocation::new(x, y, w, h), -1);
            match columns(width) {
                Some(mw) => {
                    let _ = metrics.measure(gtk::Orientation::Vertical, -1);
                    place(&metrics, 0, 0, mw, height);
                    place(&sep, mw, 0, 1, height);
                    place(&procs, mw + 1, 0, width - mw - 1, height);
                }
                None => {
                    let natural = metrics.measure(gtk::Orientation::Vertical, width.max(metrics_min)).1;
                    let mh = stacked_height(height, natural);
                    place(&metrics, 0, 0, width, mh);
                    place(&sep, 0, mh, width, 1);
                    place(&procs, 0, mh + 1, width, (height - mh - 1).max(0));
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Split(ObjectSubclass<imp::Split>) @extends gtk::LayoutManager;
}

impl Split {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_by_width() {
        assert_eq!(columns(900), Some(378));
        assert_eq!(columns(1920), Some(METRICS_MAX));
        assert_eq!(columns(800), Some(METRICS_MIN));
        assert_eq!(columns(700), None);
        assert_eq!(columns(420), None);
    }

    #[test]
    fn stacked_metrics_leave_room_for_processes() {
        assert_eq!(stacked_height(300, 900), 165);
        assert_eq!(stacked_height(1000, 400), 400);
    }
}
