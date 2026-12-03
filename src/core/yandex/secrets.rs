use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YandexTokens {
    access_token: String,
    refresh_token: String,
    expires_at_unix: u64,
}

impl YandexTokens {
    pub fn new(
        access_token: impl Into<String>,
        refresh_token: impl Into<String>,
        expires_at_unix: u64,
    ) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: refresh_token.into(),
            expires_at_unix,
        }
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    pub fn refresh_token(&self) -> &str {
        &self.refresh_token
    }
}

impl fmt::Debug for YandexTokens {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("YandexTokens")
            .field("access_token", &"REDACTED")
            .field("refresh_token", &"REDACTED")
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

pub struct YandexTokenStore(PathBuf);

impl YandexTokenStore {
    pub fn new() -> Self {
        let directory = crate::config::app_data_dir();
        Self(directory.join("yandex-session.json"))
    }

    #[cfg(test)]
    fn at(path: PathBuf) -> Self {
        Self(path)
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn load(&self) -> io::Result<Option<YandexTokens>> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            match fs::symlink_metadata(&self.0) {
                Ok(metadata)
                    if !metadata.file_type().is_file()
                        || metadata.permissions().mode() & 0o077 != 0 =>
                {
                    return Err(io::Error::other(
                        "Небезопасные права файла сессии Яндекс Музыки",
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let bytes = match fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        #[cfg(windows)]
        let bytes = crate::core::ytm::secrets::dpapi(&bytes, false)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| io::Error::other("Повреждён файл сессии Яндекс Музыки"))
    }

    pub fn save(&self, tokens: &YandexTokens) -> io::Result<()> {
        let parent = self.0.parent().ok_or_else(|| {
            io::Error::other("У файла сессии Яндекс Музыки нет родительской папки")
        })?;
        fs::create_dir_all(parent)?;
        let temp = crate::core::ytm::secrets::PrivateDir::in_directory(parent)?;
        let bytes = serde_json::to_vec(tokens).map_err(io::Error::other)?;
        #[cfg(windows)]
        return crate::config::atomic_write(
            &self.0,
            &crate::core::ytm::secrets::dpapi(&bytes, true)?,
        );
        #[cfg(not(windows))]
        {
            crate::core::ytm::secrets::write_private(&temp.path(), &bytes)?;
            fs::rename(temp.path(), &self.0)?;
            temp.close()
        }
    }

    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Default for YandexTokenStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_store() -> (YandexTokenStore, std::path::PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("term-player-yandex-test-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        (
            YandexTokenStore::at(directory.join("session.json")),
            directory,
        )
    }

    #[test]
    fn token_debug_redacts_both_oauth_secrets() {
        let tokens = YandexTokens::new("access-secret", "refresh-secret", 1234);
        let debug = format!("{tokens:?}");
        assert!(!debug.contains("access-secret"));
        assert!(!debug.contains("refresh-secret"));
        assert!(debug.contains("REDACTED"));
    }

    #[test]
    fn tokens_round_trip_and_clear() {
        let (store, directory) = temp_store();
        let tokens = YandexTokens::new("access", "refresh", 1234);

        store.save(&tokens).unwrap();
        assert_eq!(store.load().unwrap(), Some(tokens));
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);

        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn token_file_is_mode_six_hundred() {
        use std::os::unix::fs::PermissionsExt;

        let (store, directory) = temp_store();
        store
            .save(&YandexTokens::new("access", "refresh", 1234))
            .unwrap();
        let mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        fs::remove_dir_all(directory).unwrap();
    }
}
