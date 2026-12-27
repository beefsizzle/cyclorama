//! Finds the wallpapers and pictures to list.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use cyclorama::{state, Wallpaper};

/// The wallpapers in `dirs`, plus `known` ones, sorted by name.
pub fn find(dirs: &[PathBuf], known: &[Wallpaper]) -> Vec<Wallpaper> {
    let mut found = known.to_vec();
    for dir in dirs {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if is_wallpaper(&path) {
                found.extend(Wallpaper::new(&path, None));
            }
        }
    }
    // `known` comes first and the sort is stable, so theirs is the one that stays.
    found.sort_by_key(|w| (name(w).to_lowercase(), w.image.clone()));
    found.dedup_by(|a, b| a.image == b.image);
    found
}

pub fn name(wallpaper: &Wallpaper) -> String {
    let image = &wallpaper.image;
    image
        .file_stem()
        .unwrap_or(image.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The original picture and the recipe of a wallpaper, from the folders next to it.
pub fn sources(wallpaper: &Wallpaper) -> (Option<PathBuf>, Option<PathBuf>) {
    let image = &wallpaper.image;
    let (Some(dir), Some(stem)) = (image.parent(), image.file_stem()) else {
        return (None, None);
    };
    let originals = fs::read_dir(dir.join("originals")).into_iter().flatten().flatten();
    let original = originals
        .map(|file| file.path())
        .find(|p| p.file_stem() == Some(stem) && p.is_file());
    // Not `with_extension`, which would cut a name like "lake 1.5" short.
    let mut recipe = stem.to_os_string();
    recipe.push(".toml");
    let recipe = dir.join("recipes").join(recipe);
    (original, recipe.is_file().then_some(recipe))
}

/// Pictures in `dirs` that could become a wallpaper, the newest first.
pub fn pictures(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            // The metadata of the file itself, if this is a link.
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.is_file() && is_picture(&path) && !is_wallpaper(&path) {
                found.push((metadata.modified().ok(), path));
            }
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.dedup();
    found.into_iter().map(|(_, path)| path).collect()
}

/// The folders in `dir`, without the hidden ones, sorted by name.
pub fn folders(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let hidden = |p: &PathBuf| p.file_name().is_some_and(|n| n.as_bytes().starts_with(b"."));
    let files = fs::read_dir(dir)?.flatten().map(|file| file.path());
    let mut found: Vec<_> = files.filter(|p| !hidden(p) && p.is_dir()).collect();
    found.sort_by_key(|p| (p.to_string_lossy().to_lowercase(), p.clone()));
    Ok(found)
}

/// The folder that the last picture came from, if the user went there to get it.
pub fn last_folder() -> Option<PathBuf> {
    let folder = fs::read(state::state_dir()?.join("picture_folder")).ok()?;
    let folder = PathBuf::from(OsString::from_vec(folder));
    folder.is_absolute().then_some(folder)
}

/// It's no more than a convenience, so nobody has to know when it doesn't work.
pub fn remember_folder(folder: Option<&Path>) {
    let Some(dir) = state::state_dir() else {
        return;
    };
    let file = dir.join("picture_folder");
    let _ = match folder {
        Some(folder) => fs::create_dir_all(&dir)
            .is_ok_and(|()| state::replace_file(&file, folder.as_os_str().as_bytes()).is_ok()),
        None => fs::remove_file(&file).is_ok(),
    };
}

fn is_picture(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or("");
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    ["jpg", "jpeg", "png", "webp"].contains(&extension.to_ascii_lowercase().as_str())
        && !stem.starts_with('.')
        // Made by `cyclorama grid`.
        && !stem.ends_with("_grid")
}

/// The folders where new pictures usually are: this one, Pictures and Downloads.
pub fn picture_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<_> = env::current_dir().into_iter().collect();
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return dirs;
    };
    let config = env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let names = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    for (variable, usual) in [("XDG_PICTURES_DIR", "Pictures"), ("XDG_DOWNLOAD_DIR", "Downloads")] {
        let dir = user_dir(&names, variable, &home).unwrap_or(home.join(usual));
        if dir != home && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Reads a line such as `XDG_PICTURES_DIR="$HOME/Bilder"`.
fn user_dir(names: &str, variable: &str, home: &Path) -> Option<PathBuf> {
    let value = names.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == variable).then(|| value.trim().trim_matches('"'))
    })?;
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(value.into()),
    }
}

/// Looks at the first bytes only, as a folder may hold thousands of other pictures.
fn is_wallpaper(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        // An indexed PNG with settings beside it. Without them nothing would move.
        "png" => {
            path.with_extension("toml").is_file()
                && start_of(path).is_some_and(|b| b.starts_with(b"\x89PNG") && b.get(25) == Some(&3))
        }
        "lbm" | "bbm" | "iff" => start_of(path).is_some_and(|b| b.starts_with(b"FORM")),
        "json" => start_of(path).is_some_and(|b| {
            let text = String::from_utf8_lossy(&b);
            text.contains("CanvasCycle") || (text.contains("width") && text.contains("height"))
        }),
        _ => false,
    }
}

fn start_of(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(512).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wallpapers_are_listed() {
        let dir = std::env::temp_dir().join("cyclorama_test_library");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut scene = cyclorama::demo::generate_demo_scene();
        scene.config.fps = 9;
        let save = |stem: &str| {
            let png = dir.join(stem).with_extension("png");
            scene.save(&png, &png.with_extension("toml")).unwrap();
            png
        };
        save("lake");
        save("Bridge");
        fs::remove_file(save("still").with_extension("toml")).unwrap();
        // Color type 2 in the header: an ordinary picture without a palette.
        let photo = fs::read(dir.join("lake.png")).unwrap();
        fs::write(dir.join("photo.png"), [&photo[..25], &[2], &photo[26..]].concat()).unwrap();
        fs::write(dir.join("photo.toml"), "").unwrap();
        fs::write(dir.join("package.json"), "{\"name\": \"x\"}").unwrap();
        fs::write(dir.join("old.lbm"), b"FORM....ILBM").unwrap();

        // One with a config of its own, which the scan would find without it.
        let known = Wallpaper::new(&dir.join("lake.png"), Some(Path::new("/slow.toml"))).unwrap();
        let dirs = [dir.clone(), dir.join("missing"), dir.clone()];
        let found = find(&dirs, std::slice::from_ref(&known));
        let names: Vec<_> = found.iter().map(name).collect();
        assert_eq!(names, ["Bridge", "lake", "old"]);
        assert_eq!(found[1], known);

        // The other way around for pictures, without the wallpapers.
        fs::write(dir.join("photo_grid.png"), "").unwrap();
        fs::write(dir.join("Sea.JPG"), "").unwrap();
        let mut names: Vec<_> = pictures(&dirs)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["Sea.JPG", "photo.png", "still.png"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_can_have_other_names() {
        let names = "# comment\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_DOWNLOAD_DIR=\"/data/new\"\n";
        let dir = |variable| user_dir(names, variable, Path::new("/home/me"));
        assert_eq!(dir("XDG_PICTURES_DIR"), Some("/home/me/Bilder".into()));
        assert_eq!(dir("XDG_DOWNLOAD_DIR"), Some("/data/new".into()));
        assert_eq!(dir("XDG_MUSIC_DIR"), None);
    }
}
