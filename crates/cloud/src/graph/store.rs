//! Private storage for Microsoft 365 tokens.
//!
//! The token file is `microsoft365.json` in the settings folder. It is written through a private
//! temporary file (`0600` on Unix) and replaced atomically, so tokens are not readable by other
//! users on Unix and a failed write does not leave a half-written file. Removing the file signs
//! out; a stale temporary file from an interrupted save is removed too.

use std::path::{Path, PathBuf};

use zeroize::Zeroize;

use super::auth::TokenSet;
use crate::Error;
use crate::secret::write_private;

/// The name of the token file inside the settings folder.
pub const TOKEN_FILE_NAME: &str = "microsoft365.json";

/// The file Microsoft 365 tokens are kept in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicrosoftTokenStore {
    path: PathBuf,
}

impl MicrosoftTokenStore {
    /// The store in a settings folder.
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join(TOKEN_FILE_NAME) }
    }

    /// The file the tokens are kept in.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The sibling file used while a new token file is written.
    fn temp_path(&self) -> PathBuf {
        self.path.with_file_name(format!("{TOKEN_FILE_NAME}.new"))
    }

    /// Write the tokens, replacing what was there.
    pub fn save(&self, tokens: &TokenSet) -> Result<(), Error> {
        let dir = self.path.parent().ok_or_else(|| Error::Io("the settings folder is not a folder".into()))?;
        std::fs::create_dir_all(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
        let mut body =
            serde_json::to_vec_pretty(tokens).map_err(|e| Error::Io(format!("the Microsoft 365 tokens could not be written: {e}")))?;
        // Write a sibling that only the user can read, then put it in place.
        let temp = self.temp_path();
        let written = write_private(&temp, &body);
        body.zeroize();
        written?;
        if let Err(e) = std::fs::rename(&temp, &self.path) {
            let _ = std::fs::remove_file(&temp);
            return Err(Error::Io(format!("{}: {e}", self.path.display())));
        }
        Ok(())
    }

    /// The tokens, if there are any. A stale temporary file from an interrupted save is removed.
    pub fn load(&self) -> Result<Option<TokenSet>, Error> {
        let loaded = match std::fs::read(&self.path) {
            Ok(mut bytes) => {
                let parsed = serde_json::from_slice(&bytes).map_err(|e| Error::Io(format!("{}: {e}", self.path.display())));
                bytes.zeroize();
                parsed.map(Some)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Io(format!("{}: {e}", self.path.display()))),
        };
        if loaded.is_ok() {
            let _ = std::fs::remove_file(self.temp_path());
        }
        loaded
    }

    /// Forget the tokens, including a temporary file left by an interrupted save.
    pub fn clear(&self) -> Result<(), Error> {
        let main = remove_if_present(&self.path);
        let temp = remove_if_present(&self.temp_path());
        main.and(temp)
    }
}

fn remove_if_present(path: &Path) -> Result<(), Error> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Io(format!("{}: {e}", path.display()))),
    }
}
