//! The example wallpapers, which are part of the program and in the library from the start.

use std::fs;
use std::path::Path;
use std::process;

use cyclorama::{Error, Result};

use super::create;

struct Example {
    name: &'static str,
    image: &'static [u8],
    config: &'static [u8],
    original: &'static [u8],
    recipe: &'static [u8],
}

macro_rules! examples {
    ($($file:literal $name:literal,)*) => {
        &[$(Example {
            name: $name,
            image: include_bytes!(concat!("../../examples/", $file, ".png")),
            config: include_bytes!(concat!("../../examples/", $file, ".toml")),
            original: include_bytes!(concat!("../../examples/originals/", $file, ".jpg")),
            recipe: include_bytes!(concat!("../../examples/recipes/", $file, ".toml")),
        },)*]
    };
}

const EXAMPLES: &[Example] = examples! {
    "aurora" "Aurora",
    "coastal_bridge" "Coastal Bridge",
    "desert_oasis" "Desert Oasis",
    "fall_cabin" "Fall Cabin",
    "jungle_ruins" "Jungle Ruins",
    "lava_cave" "Lava Cave",
    "neon_street" "Neon Street",
    "watermill" "Watermill",
    "winter_cabin" "Winter Cabin",
    "wizard_study" "Wizard Study",
};

/// Makes the library `dir` with the examples in it, unless it's there already. So the ones that
/// the user deletes don't come back.
pub fn start_library(dir: &Path) -> Result<()> {
    // A link that leads nowhere counts as well.
    if dir.symlink_metadata().is_ok() {
        return Ok(());
    }
    // It gets its real name when everything is in it, as half of it would stay that way.
    let new = dir.with_extension(format!("new-{}", process::id()));
    let made = fill(&new).and_then(|()| match fs::rename(&new, dir) {
        // Someone else was faster.
        Err(_) if dir.is_dir() => Ok(()),
        result => result.map_err(|e| Error::Write(dir.into(), e)),
    });
    // Only still there if it wasn't needed.
    let _ = fs::remove_dir_all(&new);
    made
}

fn fill(dir: &Path) -> Result<()> {
    for folder in [dir.join("originals"), dir.join("recipes")] {
        fs::create_dir_all(&folder).map_err(|e| Error::Write(folder, e))?;
    }
    for example in EXAMPLES {
        let paths = create::files(dir, example.name, Path::new("original.jpg"));
        let contents = [example.image, example.config, example.original, example.recipe];
        for (path, content) in paths.into_iter().zip(contents) {
            fs::write(&path, content).map_err(|e| Error::Write(path, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::tui::library;

    /// A folder for the library, which isn't there yet.
    fn library_in(name: &str) -> (PathBuf, PathBuf) {
        let home = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&home);
        let dir = home.join("share/cyclorama");
        (home, dir)
    }

    #[test]
    fn a_new_library_has_the_examples() {
        let (home, dir) = library_in("cyclorama_test_examples");
        start_library(&dir).unwrap();
        let found = library::find(std::slice::from_ref(&dir), &[]);
        let names: Vec<_> = found.iter().map(library::name).collect();
        assert_eq!(names, EXAMPLES.iter().map(|e| e.name).collect::<Vec<_>>());
        for wallpaper in &found {
            assert!(!wallpaper.load().unwrap().config.cycles.is_empty());
            // So that it can be changed.
            let (original, recipe) = library::sources(wallpaper);
            assert!(original.is_some() && recipe.is_some());
        }
        // Nothing else stays behind.
        assert_eq!(fs::read_dir(dir.parent().unwrap()).unwrap().count(), 1);

        // Deleted ones stay away.
        fs::remove_file(dir.join("Aurora.png")).unwrap();
        start_library(&dir).unwrap();
        assert!(!dir.join("Aurora.png").exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn your_own_library_stays() {
        let (home, dir) = library_in("cyclorama_test_examples_own");
        fs::create_dir_all(&dir).unwrap();
        start_library(&dir).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_library_that_cannot_be_made_is_an_error() {
        let (home, dir) = library_in("cyclorama_test_examples_fail");
        fs::create_dir_all(&home).unwrap();
        // A file where the folder has to come.
        fs::write(home.join("share"), "").unwrap();
        assert!(start_library(&dir).is_err());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn no_example_is_forgotten() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap().path());
        let images = files.filter(|p| p.extension().is_some_and(|e| e == "png"));
        // The demo makes its own scene.
        assert_eq!(images.filter(|p| !p.ends_with("demo_scene.png")).count(), EXAMPLES.len());
    }
}
