use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use mojave_core::tiling::Rect;

type Placer = Box<dyn Fn(i32, i32) -> Vec<(gtk::Widget, Rect)>>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TileLayout {
        pub(super) placer: RefCell<Option<Placer>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileLayout {
        const NAME: &'static str = "MojaveTileLayout";
        type Type = super::TileLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for TileLayout {}

    impl LayoutManagerImpl for TileLayout {
        fn request_mode(&self, _widget: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, _widget: &gtk::Widget, _o: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            let placed = self.placer.borrow().as_ref().map(|f| f(width, height)).unwrap_or_default();
            let mut child = widget.first_child();
            while let Some(c) = child {
                match placed.iter().find(|(w, _)| *w == c) {
                    Some((_, r)) => {
                        c.set_child_visible(true);

                        let _ = c.measure(gtk::Orientation::Horizontal, -1);
                        let _ = c.measure(gtk::Orientation::Vertical, -1);
                        let alloc = gtk::Allocation::new(
                            r.x.round() as i32,
                            r.y.round() as i32,
                            r.w.round() as i32,
                            r.h.round() as i32,
                        );
                        c.size_allocate(&alloc, -1);
                    }
                    None => c.set_child_visible(false),
                }
                child = c.next_sibling();
            }
        }
    }
}

glib::wrapper! {
    pub struct TileLayout(ObjectSubclass<imp::TileLayout>) @extends gtk::LayoutManager;
}

impl TileLayout {
    pub fn new(placer: impl Fn(i32, i32) -> Vec<(gtk::Widget, Rect)> + 'static) -> Self {
        let this: Self = glib::Object::new();
        *this.imp().placer.borrow_mut() = Some(Box::new(placer));
        this
    }
}
