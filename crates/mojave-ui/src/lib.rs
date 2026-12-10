pub mod appearance;
pub mod ctx;
pub mod daemon;
pub mod feed;
pub mod format;
pub mod icons;
pub mod shortcuts;
pub mod standalone;
pub mod theme;
pub mod wallpaper;
pub mod widgets;

pub use ctx::{Clock, ConfigHandle, Ctx, Host, Notifier};
pub use feed::{Feed, Status};
pub use icons::{Icon, IconView};
pub use theme::ThemeController;

pub use gtk;
