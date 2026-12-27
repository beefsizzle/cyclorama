//! Remembers the last wallpaper the user chose, so `cyclorama run` can bring it back.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::scene::Scene;

/// A wallpaper as the user picked it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wallpaper {
    pub image: PathBuf,
    /// Only set when the config isn't the sidecar next to the picture.
    pub config: Option<PathBuf>,
}

impl Wallpaper {
    /// Makes the paths absolute, so they still work from another directory.
    pub fn new(image: &Path, config: Option<&Path>) -> Result<Self> {
        Ok(Self {
            image: std::path::absolute(image)?,
            config: config.map(std::path::absolute).transpose()?,
        })
    }

    pub fn load(&self) -> Result<Scene> {
        Scene::load(&self.image, self.config.as_deref())
    }

    pub fn config_path(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(|| Scene::sidecar_path_for(&self.image))
    }

    /// The last remembered wallpaper, or `None` if there isn't one yet.
    pub fn last() -> Result<Option<Self>> {
        match state_file() {
            Some(path) => read(&path),
            None => Ok(None),
        }
    }

    pub fn remember(&self) -> Result<()> {
        let path = state_file()
            .ok_or_else(|| Error::Usage("neither XDG_STATE_HOME nor HOME is set".into()))?;
        write(&path, self)
    }

    /// The wallpaper itself works without it, so a mistake here only gets a message.
    pub fn remember_or_warn(&self) {
        if let Err(e) = self.remember() {
            eprintln!("cyclorama: can't remember this wallpaper: {e}");
        }
    }
}

fn state_file() -> Option<PathBuf> {
    Some(state_dir()?.join("wallpaper.toml"))
}

/// `$XDG_STATE_HOME/cyclorama`, normally `~/.local/state/cyclorama`.
pub fn state_dir() -> Option<PathBuf> {
    user_dir("XDG_STATE_HOME", ".local/state")
}

/// Where the user keeps wallpapers: `$XDG_DATA_HOME/cyclorama`, normally `~/.local/share/cyclorama`.
pub fn library_dir() -> Option<PathBuf> {
    user_dir("XDG_DATA_HOME", ".local/share")
}

/// For files that may go away: `$XDG_CACHE_HOME/cyclorama`, normally `~/.cache/cyclorama`.
pub fn cache_dir() -> Option<PathBuf> {
    user_dir("XDG_CACHE_HOME", ".cache")
}

fn user_dir(variable: &str, fallback: &str) -> Option<PathBuf> {
    let absolute = |name| env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(variable).or_else(|| absolute("HOME").map(|home| home.join(fallback)))?;
    Some(base.join("cyclorama"))
}

fn read(path: &Path) -> Result<Option<Wallpaper>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::File(path.into(), e)),
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| Error::Usage(format!("{} is damaged: {e}", path.display())))
}

fn write(path: &Path, wallpaper: &Wallpaper) -> Result<()> {
    let text = toml::to_string(wallpaper)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    replace_file(path, text.as_bytes())
}

/// Writes the new file beside the old one first, so a crash can't leave half of it.
pub fn replace_file(path: &Path, content: &[u8]) -> Result<()> {
    let failed = |e| Error::Write(path.into(), e);
    // The file itself, if `path` is a link to it.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let mut partial = target.clone().into_os_string();
    partial.push(".new");
    fs::write(&partial, content).map_err(failed)?;
    if let Ok(old) = fs::metadata(&target) {
        fs::set_permissions(&partial, old.permissions()).map_err(failed)?;
    }
    fs::rename(&partial, &target).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_is_remembered() {
        let dir = env::temp_dir().join("cyclorama_test_state");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("new/wallpaper.toml");
        assert_eq!(read(&path).unwrap(), None);

        for config in [None, Some(Path::new("/walls/slow.toml"))] {
            let wallpaper = Wallpaper::new(Path::new("/walls/lake \"1\".png"), config).unwrap();
            write(&path, &wallpaper).unwrap();
            assert_eq!(read(&path).unwrap(), Some(wallpaper));
        }

        fs::write(&path, "image = ").unwrap();
        assert!(read(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_paths_become_absolute() {
        let wallpaper = Wallpaper::new(Path::new("lake.png"), None).unwrap();
        assert!(wallpaper.image.is_absolute());
        assert_eq!(wallpaper.config_path(), wallpaper.image.with_extension("toml"));
    }
}
