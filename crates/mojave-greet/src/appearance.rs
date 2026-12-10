use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use gtk::gdk;
use mojave_core::Config;
use mojave_core::UiStyle;
use mojave_core::config::Displays;
use mojave_core::profile::{LoginProfile, LoginWallpaper, MAX_PROFILE_BYTES, PROFILE_DIR, PROFILE_DIR_ENV};
use mojave_core::profile::{profile_file, wallpaper_file};
use mojave_platform::Platform;
use mojave_ui::wallpaper::{ViewSource, WallpaperView};
use mojave_ui::{Clock, ConfigHandle, Ctx, ThemeController, appearance};

use crate::users::User;

pub fn profile_dir() -> PathBuf {
    std::env::var_os(PROFILE_DIR_ENV)
        .filter(|p| !p.is_empty())
        .map_or_else(|| PathBuf::from(PROFILE_DIR), PathBuf::from)
}

pub fn read_profile(dir: &Path, uid: u32) -> Option<LoginProfile> {
    let path = dir.join(profile_file(uid));
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("mojave-greet: {}: {e}", path.display());
            }
            return None;
        }
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        eprintln!("mojave-greet: {}: not a regular file", path.display());
        return None;
    }
    let mut text = String::new();
    let read = (&mut file).take(MAX_PROFILE_BYTES as u64 + 1).read_to_string(&mut text);
    match read.map_err(|e| e.to_string()).and_then(|_| LoginProfile::parse(&text)) {
        Ok(profile) => Some(profile),
        Err(e) => {
            eprintln!("mojave-greet: {}: {e}", path.display());
            None
        }
    }
}

pub fn config_for(profile: &LoginProfile) -> Config {
    let mut config = Config::default();
    profile.apply(&mut config);
    config
}

pub fn view_source(profile: &LoginProfile, dir: &Path, uid: Option<u32>) -> ViewSource {
    match (profile.wallpaper, uid) {
        (LoginWallpaper::Image, Some(uid)) => {
            ViewSource::Image { path: dir.join(wallpaper_file(uid)), scaling: profile.scaling }
        }
        (LoginWallpaper::Scene(id), _) => {
            ViewSource::Scene { id, animate: profile.animate_wallpaper, fps: profile.fps }
        }
        (LoginWallpaper::Image, None) => {
            let fallback = LoginProfile::system(profile.style);
            view_source(&fallback, dir, None)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Initial {
    pub selected: usize,
    pub look: Option<usize>,
}

pub fn choose_initial(users: &[User], has_profile: &[bool], last: Option<&str>) -> Initial {
    let last = last.and_then(|name| users.iter().position(|u| u.name == name));
    let owners: Vec<usize> = (0..users.len()).filter(|&i| has_profile.get(i) == Some(&true)).collect();
    let look = last.filter(|i| owners.contains(i)).or_else(|| if let [only] = owners[..] { Some(only) } else { None });
    Initial { selected: last.or(look).unwrap_or(0), look }
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    system: LoginProfile,
    entries: Vec<(u32, Option<LoginProfile>)>,
}

impl Store {
    pub fn load(dir: PathBuf, users: &[User], system: LoginProfile) -> Store {
        let entries = users.iter().map(|u| (u.uid, read_profile(&dir, u.uid))).collect();
        Store { dir, system, entries }
    }

    pub fn system_only(style: UiStyle) -> Store {
        Store { dir: PathBuf::new(), system: LoginProfile::system(style), entries: Vec::new() }
    }

    pub fn profile(&self, user: Option<usize>) -> &LoginProfile {
        user.and_then(|i| self.entries.get(i)).and_then(|(_, p)| p.as_ref()).unwrap_or(&self.system)
    }

    pub fn source(&self, user: Option<usize>) -> ViewSource {
        let uid = user.and_then(|i| self.entries.get(i)).filter(|(_, p)| p.is_some()).map(|(uid, _)| *uid);
        view_source(self.profile(user), &self.dir, uid)
    }

    pub fn has_profiles(&self) -> Vec<bool> {
        self.entries.iter().map(|(_, p)| p.is_some()).collect()
    }
}

pub fn restore_displays(platform: &Platform, profile: &LoginProfile) {
    if profile.outputs.is_empty() {
        return;
    }
    let displays: Displays = config_for(profile).displays;
    if let Err(e) = platform.display.apply_outputs(&displays) {
        eprintln!("mojave-greet: restoring the display layout: {e}; keeping the current one");
    }
}

pub fn context(platform: Platform, profile: &LoginProfile) -> Ctx {
    let display = gdk::Display::default().expect("a display");
    let config = ConfigHandle::in_memory(config_for(profile));
    let clock = Clock::default();
    let initial = appearance::target(&config.get(), &clock.now());
    let theme = ThemeController::install(&display, initial);
    {
        let a = &config.get().appearance;
        theme.set_style(a.style);
        theme.set_fonts(&a.ui_font, &a.mono_font, a.font_size);
    }
    let ctx = Ctx::new(platform, theme, config, clock, false);
    appearance::drive(&ctx);
    ctx
}

pub struct Looks {
    store: Store,
    ctx: Ctx,
    wallpapers: Wallpapers,
}

impl Looks {
    pub fn new(store: Store, ctx: Ctx, initial: Option<usize>) -> Looks {
        let wallpapers = Wallpapers::new(ctx.theme.clone(), store.source(initial));
        Looks { store, ctx, wallpapers }
    }

    pub fn show(&self, user: Option<usize>) {
        let profile = self.store.profile(user).clone();
        self.ctx.config.update(|c| *c = config_for(&profile));
        self.wallpapers.set(self.store.source(user));
    }

    pub fn wallpapers(&self) -> &Wallpapers {
        &self.wallpapers
    }
}

pub struct Wallpapers {
    theme: ThemeController,
    source: RefCell<ViewSource>,
    main: RefCell<Option<WallpaperView>>,
    covers: RefCell<Vec<WallpaperView>>,
}

impl Wallpapers {
    fn new(theme: ThemeController, source: ViewSource) -> Self {
        Wallpapers { theme, source: RefCell::new(source), main: RefCell::default(), covers: RefCell::default() }
    }

    pub fn main(&self) -> WallpaperView {
        let view = WallpaperView::new(&self.theme, self.source.borrow().clone());
        *self.main.borrow_mut() = Some(view.clone());
        view
    }

    pub fn cover(&self) -> WallpaperView {
        let view = WallpaperView::new(&self.theme, self.source.borrow().clone());
        self.covers.borrow_mut().push(view.clone());
        view
    }

    pub fn drop_covers(&self) {
        self.covers.borrow_mut().clear();
    }

    pub fn set(&self, source: ViewSource) {
        if *self.source.borrow() == source {
            return;
        }
        self.source.replace(source.clone());
        if let Some(main) = &*self.main.borrow() {
            main.set_source(source.clone());
        }
        for cover in self.covers.borrow().iter() {
            cover.set_source(source.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::config::{OutputConfig, Placement};
    use mojave_core::phase::{AppearanceMode, Phase};
    use mojave_core::system::Resolution;
    use mojave_core::wallpaper::{Scaling, SceneId, WallpaperSource};
    use std::fs;
    use std::os::unix::fs::symlink;

    fn user(name: &str, uid: u32) -> User {
        User { name: name.into(), full_name: None, uid }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mojave-greet-looks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn desktop_config() -> Config {
        let mut c = Config::default();
        c.apply_style(UiStyle::Console);
        c.appearance.mode = AppearanceMode::Fixed(Phase::Dusk);
        c.appearance.latitude = Some(52.37);
        c.appearance.longitude = Some(4.89);
        c.appearance.mono_font = "IBM Plex Mono".into();
        c.appearance.font_size = 11.0;
        c.wallpaper.source = WallpaperSource::Scene(SceneId::HarbourNeonSkyline);
        c.wallpaper.animate = false;
        c.displays.outputs.insert(
            "Virtual-1".into(),
            OutputConfig {
                enabled: true,
                mode: Some(Resolution { width: 1920, height: 1080 }),
                placement: Placement::Right,
                primary: true,
            },
        );
        c
    }

    #[test]
    fn a_fresh_greeter_process_reproduces_the_desktop_appearance_from_the_stored_profile() {
        let dir = scratch("persist");
        let desktop = desktop_config();
        let published = LoginProfile::from_config(&desktop, false);
        fs::write(dir.join(profile_file(1001)), published.to_toml()).unwrap();

        let users = [user("tim", 1001)];
        let store = Store::load(dir.clone(), &users, LoginProfile::system(UiStyle::Modern));
        let shown = config_for(store.profile(Some(0)));
        assert_eq!(shown.appearance.style, desktop.appearance.style);
        assert_eq!(shown.appearance.mode, desktop.appearance.mode);
        assert_eq!(shown.appearance.mono_font, "IBM Plex Mono");
        assert_eq!(shown.appearance.font_size, 11.0);
        assert_eq!(shown.appearance.location(), Some((52.0, 5.0)));
        assert_eq!(shown.displays, desktop.displays);
        assert_eq!(
            store.source(Some(0)),
            ViewSource::Scene { id: SceneId::HarbourNeonSkyline, animate: false, fps: desktop.wallpaper.fps() }
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_image_profile_points_at_the_users_published_picture() {
        let dir = scratch("image");
        let mut c = desktop_config();
        c.wallpaper.source = WallpaperSource::Imported("0123456789abcdef".into());
        c.wallpaper.scaling = Scaling::Fit;
        fs::write(dir.join(profile_file(1002)), LoginProfile::from_config(&c, true).to_toml()).unwrap();
        let store =
            Store::load(dir.clone(), &[user("ann", 1002), user("bob", 1003)], LoginProfile::system(UiStyle::Soft));
        assert_eq!(store.source(Some(0)), ViewSource::Image { path: dir.join("1002.png"), scaling: Scaling::Fit });
        assert!(matches!(store.source(Some(1)), ViewSource::Scene { .. }), "no profile: the system look");
        assert_eq!(store.profile(Some(1)).style, UiStyle::Soft);
        assert_eq!(store.profile(None).style, UiStyle::Soft);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn profiles_are_read_defensively() {
        let dir = scratch("defensive");
        let outside = scratch("outside");
        fs::write(outside.join("secret.toml"), LoginProfile::default().to_toml()).unwrap();
        symlink(outside.join("secret.toml"), dir.join("1.toml")).unwrap();
        assert!(read_profile(&dir, 1).is_none(), "symlinks are not followed");

        fs::write(dir.join("2.toml"), "style = \"modern\"\n".to_owned() + &"#".repeat(MAX_PROFILE_BYTES)).unwrap();
        assert!(read_profile(&dir, 2).is_none(), "oversize");
        fs::write(dir.join("3.toml"), "not toml at all [").unwrap();
        assert!(read_profile(&dir, 3).is_none());
        fs::write(dir.join("4.toml"), "style = \"modern\"\nexec = \"/bin/sh\"\n").unwrap();
        assert!(read_profile(&dir, 4).is_none(), "unknown keys");
        fs::create_dir(dir.join("5.toml")).unwrap();
        assert!(read_profile(&dir, 5).is_none(), "not a regular file");
        assert!(read_profile(&dir, 6).is_none(), "missing");
        fs::write(dir.join("7.toml"), LoginProfile::default().to_toml()).unwrap();
        assert!(read_profile(&dir, 7).is_some());
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn the_first_look_is_deterministic() {
        let users = [user("ann", 1), user("bob", 2), user("cyd", 3)];
        let pick = |has: [bool; 3], last: Option<&str>| choose_initial(&users, &has, last);
        let at = |selected, look| Initial { selected, look };
        assert_eq!(pick([true, true, false], Some("bob")), at(1, Some(1)), "the remembered user's profile");
        assert_eq!(pick([true, true, true], Some("zed")), at(0, None), "several profiles, nobody remembered");
        assert_eq!(pick([false, true, false], None), at(1, Some(1)), "the only profile");
        assert_eq!(pick([false, true, false], Some("cyd")), at(2, Some(1)), "last user has none: the only profile");
        assert_eq!(pick([false, false, false], Some("cyd")), at(2, None), "the system look");
        assert_eq!(pick([false, false, false], None), at(0, None));
        assert_eq!(pick([true, true, false], Some("cyd")), at(2, None), "ambiguous: the system look");
        assert_eq!(choose_initial(&[], &[], None), at(0, None));
    }

    #[test]
    fn display_restore_data_comes_from_the_profile_outputs() {
        let profile = LoginProfile::from_config(&desktop_config(), false);
        assert_eq!(config_for(&profile).displays, desktop_config().displays);
        assert!(config_for(&LoginProfile::system(UiStyle::Modern)).displays.outputs.is_empty());
    }
}
