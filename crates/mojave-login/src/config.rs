use std::fs;
use std::io;
use std::path::Path;

use mojave_core::UiStyle;
use serde::{Deserialize, Deserializer};

pub const DEFAULT_PATH: &str = "/usr/local/etc/mojave/login.toml";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LoginConfig {
    pub vt: u32,
    pub display: u32,
    pub xorg: String,
    pub xorg_args: Vec<String>,
    pub greeter: Vec<String>,
    pub greeter_user: String,
    pub pam_service: String,
    pub autologin_user: Option<String>,
    pub autologin_command: Vec<String>,
    pub scale: Option<u32>,
    pub xkb_layout: Option<String>,
    pub xkb_variant: Option<String>,
    pub xkb_options: Option<String>,
    #[serde(deserialize_with = "style_or_modern")]
    pub style: UiStyle,
}

fn style_or_modern<'de, D: Deserializer<'de>>(d: D) -> Result<UiStyle, D::Error> {
    let name = String::deserialize(d)?;
    Ok(UiStyle::ALL.into_iter().find(|s| s.id() == name).unwrap_or_else(|| {
        eprintln!("mojave-login: unknown style `{name}`; using modern");
        UiStyle::Modern
    }))
}

impl Default for LoginConfig {
    fn default() -> Self {
        LoginConfig {
            vt: 9,
            display: 0,
            xorg: "/usr/local/bin/Xorg".into(),
            xorg_args: vec!["-nolisten".into(), "tcp".into()],
            greeter: vec!["/usr/local/bin/mojave-greet".into()],
            greeter_user: "_mojave".into(),
            pam_service: "mojave".into(),
            autologin_user: None,
            autologin_command: vec!["/usr/local/bin/mojave-session".into()],
            scale: None,
            xkb_layout: None,
            xkb_variant: None,
            xkb_options: None,
            style: UiStyle::Modern,
        }
    }
}

impl LoginConfig {
    pub fn scale(&self) -> Option<u32> {
        self.scale.filter(|&s| s > 1)
    }

    pub fn parse(text: &str) -> Result<LoginConfig, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn load(path: &Path) -> Result<LoginConfig, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(LoginConfig::default()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(LoginConfig::parse("").unwrap(), LoginConfig::default());
    }

    #[test]
    fn parses_autologin_user() {
        let cfg = LoginConfig::parse("autologin_user = \"tim\"\nvt = 7\n").unwrap();
        assert_eq!(cfg.autologin_user.as_deref(), Some("tim"));
        assert_eq!(cfg.vt, 7);
        assert_eq!(cfg.greeter_user, "_mojave");
    }

    #[test]
    fn scale_one_or_zero_means_unscaled() {
        assert_eq!(LoginConfig::parse("scale = 2").unwrap().scale(), Some(2));
        assert_eq!(LoginConfig::parse("scale = 1").unwrap().scale(), None);
        assert_eq!(LoginConfig::parse("scale = 0").unwrap().scale(), None);
    }

    #[test]
    fn style_parses_and_unknown_falls_back_to_modern() {
        assert_eq!(LoginConfig::parse("style = \"soft\"").unwrap().style, UiStyle::Soft);
        assert_eq!(LoginConfig::parse("style = \"glass\"").unwrap().style, UiStyle::Modern);
        assert_eq!(LoginConfig::parse("").unwrap().style, UiStyle::Modern);
    }

    #[test]
    fn shipped_config_matches_defaults() {
        let shipped = include_str!("../../../dist/freebsd/login.toml");
        assert_eq!(LoginConfig::parse(shipped).unwrap(), LoginConfig::default());
    }
}
