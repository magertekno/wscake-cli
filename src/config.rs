//! Pengaturan dan lokasi berkas.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub theme: String,
    pub read_receipts: bool,
    pub typing: bool,
    pub notify: bool,
    pub animations: bool,
    /// Kode bahasa; kosong berarti ikut sistem.
    pub language: String,
    /// Tampilkan pesan tombol dan daftar, yang tidak resmi untuk akun biasa.
    pub experimental: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: "stroberi".into(),
            read_receipts: true,
            typing: true,
            notify: true,
            animations: true,
            language: String::new(),
            experimental: false,
        }
    }
}

impl Config {
    pub fn load(dir: &Path) -> Result<Self> {
        match std::fs::read_to_string(dir.join("config.toml")) {
            Ok(text) => toml::from_str(&text).context(tr!("config.toml tidak bisa dibaca")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context(tr!("config.toml tidak bisa dibuka")),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        Ok(std::fs::write(
            dir.join("config.toml"),
            toml::to_string_pretty(self)?,
        )?)
    }
}

/// `$WSCAKE_HOME`, lalu folder data bawaan sistem.
pub fn data_dir() -> Result<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = env("WSCAKE_HOME") {
        return Ok(dir);
    }
    if cfg!(windows) {
        return Ok(env("LOCALAPPDATA")
            .context(tr!("LOCALAPPDATA tidak ada"))?
            .join("wscake"));
    }
    let home = || env("HOME").context(tr!("HOME tidak ada"));
    if cfg!(target_os = "macos") {
        return Ok(home()?.join("Library/Application Support/wscake"));
    }
    Ok(match env("XDG_DATA_HOME") {
        Some(d) => d,
        None => home()?.join(".local/share"),
    }
    .join("wscake"))
}

/// Sesi dan arsip setara dengan akunmu, jadi hanya pemilik yang boleh membacanya.
pub fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let c: Config = toml::from_str("theme = \"matcha\"").unwrap();
        assert_eq!(
            c,
            Config {
                theme: "matcha".into(),
                ..Default::default()
            }
        );
    }
}
