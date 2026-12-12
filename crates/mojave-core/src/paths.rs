use std::env;
use std::path::PathBuf;

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
        .join("mojave")
}

pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn wallpaper_dir() -> PathBuf {
    data_dir().join("wallpapers")
}

pub fn config_file() -> PathBuf {
    env::var_os("MOJAVE_CONFIG").map(PathBuf::from).unwrap_or_else(|| config_dir().join("config.toml"))
}

pub fn alacritty_config() -> PathBuf {
    config_dir().join("alacritty").join("alacritty.toml")
}

pub fn alacritty_theme() -> PathBuf {
    config_dir().join("alacritty").join("phase.toml")
}

pub fn alacritty_user_configs() -> Vec<PathBuf> {
    let home = home();
    let xdg = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let mut found = Vec::with_capacity(4);
    for p in [
        xdg.join("alacritty").join("alacritty.toml"),
        xdg.join("alacritty.toml"),
        home.join(".config").join("alacritty").join("alacritty.toml"),
        home.join(".alacritty.toml"),
    ] {
        if !found.contains(&p) {
            found.push(p);
        }
    }
    found
}

pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return dir.join("mojave");
    }
    let user = env::var("USER").unwrap_or_else(|_| "user".into());
    env::temp_dir().join(format!("mojave-{user}"))
}

pub fn socket_path() -> PathBuf {
    env::var_os("MOJAVE_SOCKET").map(PathBuf::from).unwrap_or_else(|| runtime_dir().join("mojaved.sock"))
}
