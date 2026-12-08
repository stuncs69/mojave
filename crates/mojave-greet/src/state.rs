use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GreeterState {
    pub last_user: Option<String>,
    pub last_session: Option<String>,
}

impl GreeterState {
    pub fn load(path: &Path) -> GreeterState {
        fs::read_to_string(path).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }
}

pub fn default_path() -> PathBuf {
    std::env::var_os("MOJAVE_GREET_STATE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| mojave_core::paths::state_dir().join("greeter.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("mojave-greet-state-{}", std::process::id()));
        let path = dir.join("nested/greeter.toml");
        assert_eq!(GreeterState::load(&path), GreeterState::default());
        let state = GreeterState { last_user: Some("tim".into()), last_session: Some("mojave".into()) };
        state.save(&path).unwrap();
        assert_eq!(GreeterState::load(&path), state);
        fs::write(&path, "last_user = [").unwrap();
        assert_eq!(GreeterState::load(&path), GreeterState::default());
        fs::remove_dir_all(&dir).unwrap();
    }
}
