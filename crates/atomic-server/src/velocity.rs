//! `[velocity]` in `server.toml` or `network.toml`, see `docs/velocity.md`.

use atomic_protocol::velocity::Secret;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{fmt, fs};

/// Counts more than the file, for panels where one sets variables.
const VARIABLE: &str = "ATOMIC_VELOCITY_SECRET";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// `online-mode` of the proxy: whether ids of players come from Mojang.
    pub online_mode: bool,
    /// From the folder of the server.
    secret_file: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Self { online_mode: true, secret_file: "forwarding.secret".into() }
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "online_mode {}, secret_file {}", self.online_mode, self.secret_file.display())
    }
}

/// `online_mode` is the one of the server itself.
pub fn check(settings: Option<&Settings>, online_mode: bool) -> Result<(), String> {
    if settings.is_some() && online_mode {
        return Err("With [velocity], set online_mode = false above it. The proxy asks Mojang who players are, and cannot \
                    connect to a server that asks as well. online_mode under [velocity] has to be the same as in velocity.toml."
            .into());
    }
    Ok(())
}

impl Settings {
    /// The server must not start without a secret, or anybody could join as anybody.
    pub fn secret(&self, root: &Path) -> Result<Secret, String> {
        self.secret_or(std::env::var(VARIABLE).ok(), root)
    }

    fn secret_or(&self, variable: Option<String>, root: &Path) -> Result<Secret, String> {
        if let Some(secret) = variable.as_deref().and_then(Secret::from_text) {
            return Ok(secret);
        }
        let path = root.join(&self.secret_file);
        let how = format!("Copy forwarding.secret of your Velocity proxy there, or set {VARIABLE}.");
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("[velocity] needs a secret. {}: {e}. {how}", path.display()))?;
        Secret::from_text(&text).ok_or_else(|| format!("[velocity] needs a secret. {} is empty. {how}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_no_way_without_a_secret() {
        let root = std::env::temp_dir().join(format!("atomic-velocity-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let settings = Settings::default();
        assert!(settings.secret_or(None, &root).unwrap_err().contains("forwarding.secret"));
        assert!(settings.secret_or(Some(String::new()), &root).is_err());
        assert!(settings.secret_or(Some("abc".into()), &root).is_ok());
        fs::write(root.join("forwarding.secret"), "\n").unwrap();
        assert!(settings.secret_or(None, &root).unwrap_err().contains("is empty"));
        fs::write(root.join("forwarding.secret"), "abc\n").unwrap();
        assert!(settings.secret_or(None, &root).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_one_of_them_asks_mojang() {
        let settings = Settings::default();
        assert!(check(Some(&settings), true).is_err());
        assert!(check(Some(&settings), false).is_ok() && check(None, true).is_ok());
    }
}
