//! Where a client keeps its session (device keys, account, Signal state).

use std::future::Future;
use std::path::PathBuf;

use anyhow::Result;

use crate::session::Session;

/// Persistent storage for one instance's session. Saves must be durable
/// before they return: the session holds private keys and ratchet state
/// that cannot be recovered.
pub trait Store: Send + Sync + 'static {
    fn load(&self) -> impl Future<Output = Result<Option<Session>>> + Send;
    fn save(&self, session: &Session) -> impl Future<Output = Result<()>> + Send;
    /// Removes the session, e.g. after a logout.
    fn clear(&self) -> impl Future<Output = Result<()>> + Send;
}

/// A JSON file written atomically with mode 0600.
#[derive(Debug, Clone)]
pub struct FileStore {
    pub path: PathBuf,
}

impl FileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl Store for FileStore {
    async fn load(&self) -> Result<Option<Session>> {
        Session::load(&self.path)
    }

    async fn save(&self, session: &Session) -> Result<()> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        session.save(&self.path)
    }

    async fn clear(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}
