use mojave_core::config::Action;

#[cfg(not(feature = "dbus"))]
pub async fn control(_action: &Action) -> Result<(), String> {
    Err("media keys need mojaved built with the dbus feature".into())
}

#[cfg(feature = "dbus")]
mod session {
    use std::sync::{Mutex, PoisonError};

    use tokio::sync::OnceCell;
    use zbus::{Connection, OwnedVariant, Variant};

    use super::Action;
    use crate::tray::bus::call;

    const PREFIX: &str = "org.mpris.MediaPlayer2.";
    const PATH: &str = "/org/mpris/MediaPlayer2";
    const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

    static CONN: OnceCell<Connection> = OnceCell::const_new();
    static LAST: Mutex<Option<String>> = Mutex::new(None);

    async fn players(conn: &Connection) -> Result<Vec<String>, String> {
        let reply =
            call(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", &())
                .await?;
        let names = reply.body().deserialize::<Vec<String>>().map_err(|e| e.to_string())?;
        Ok(names.into_iter().filter(|n| n.starts_with(PREFIX)).collect())
    }

    async fn playing(conn: &Connection, name: &str) -> bool {
        let Ok(reply) =
            call(conn, name, PATH, "org.freedesktop.DBus.Properties", "Get", &(PLAYER, "PlaybackStatus")).await
        else {
            return false;
        };
        let status =
            reply.body().deserialize::<OwnedVariant>().ok().and_then(|v| Variant::from(v).downcast::<String>().ok());
        status.as_deref() == Some("Playing")
    }

    pub fn fallback<'a>(names: &'a [String], last: Option<&str>) -> Option<&'a String> {
        last.and_then(|last| names.iter().find(|n| *n == last)).or_else(|| names.first())
    }

    async fn choose(conn: &Connection, names: &[String]) -> Option<String> {
        for name in names {
            if playing(conn, name).await {
                return Some(name.clone());
            }
        }
        let last = LAST.lock().unwrap_or_else(PoisonError::into_inner).clone();
        fallback(names, last.as_deref()).cloned()
    }

    pub async fn control(action: &Action) -> Result<(), String> {
        let method = match action {
            Action::MediaPlayPause => "PlayPause",
            Action::MediaNext => "Next",
            Action::MediaPrevious => "Previous",
            _ => return Err("not a media action".into()),
        };
        let conn = CONN.get_or_try_init(|| async { Connection::session().await.map_err(|e| e.to_string()) }).await?;
        let names = players(conn).await?;
        let target = choose(conn, &names).await.ok_or("No media player is running")?;
        call(conn, &target, PATH, PLAYER, method, &()).await?;
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(target);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn falls_back_to_last_then_first() {
            let names = vec![format!("{PREFIX}a"), format!("{PREFIX}b")];
            assert_eq!(fallback(&names, Some(&names[1])), Some(&names[1]));
            assert_eq!(fallback(&names, Some("gone")), Some(&names[0]));
            assert_eq!(fallback(&names, None), Some(&names[0]));
            assert_eq!(fallback(&[], None), None);
        }
    }
}

#[cfg(feature = "dbus")]
pub use session::control;
