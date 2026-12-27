//! Changes the settings of one wallpaper, straight in its config file.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use cyclorama::{state, Error, Result, ScaleMode, Scene, SceneConfig, Wallpaper};
use ratatui::widgets::ListState;
use toml_edit::{value, DocumentMut, Item, TableLike, Value};

use super::preview::part_name;

const SCALES: [(ScaleMode, &str, &str); 4] = [
    (ScaleMode::Cover, "cover", "Fills the screen."),
    (ScaleMode::Contain, "contain", "Shows the whole picture."),
    (ScaleMode::Integer, "integer", "Keeps every pixel the same size."),
    (ScaleMode::Stretch, "stretch", "Ignores the shape of the picture."),
];
const MAX_FPS: u32 = 60;
const MAX_RATE: f32 = 30.0;

#[derive(Clone, Copy, PartialEq)]
enum Setting {
    Scale,
    Background,
    Fps,
    Blend,
    Crisp,
    /// The speed of one cycle.
    Rate(usize),
}

pub struct Settings {
    pub wallpaper: Wallpaper,
    pub config: SceneConfig,
    pub list: ListState,
    path: PathBuf,
    /// The file as it was, or `None` if there wasn't one.
    original: Option<String>,
    original_config: SceneConfig,
    /// Backgrounds to choose from, with their names.
    backgrounds: Vec<([u8; 3], &'static str)>,
}

impl Settings {
    pub fn open(wallpaper: &Wallpaper, scene: &Scene) -> Result<Self> {
        let path = wallpaper.config_path();
        let original = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(Error::File(path, e)),
        };
        // Not the scene's own, as the file may have changed since that was loaded.
        let config = match &original {
            Some(text) => SceneConfig::from_toml_str(text)?,
            None => scene.config.clone(),
        };
        let mut backgrounds = vec![
            ([0, 0, 0], "black"),
            ([64, 64, 64], "dark gray"),
            ([160, 160, 160], "light gray"),
            ([255, 255, 255], "white"),
            (edge_color(scene), "like the picture"),
        ];
        let own = config.background;
        if backgrounds.iter().all(|(color, _)| *color != own) {
            backgrounds.push((own, "custom"));
        }
        Ok(Self {
            wallpaper: wallpaper.clone(),
            config: config.clone(),
            list: ListState::default().with_selected(Some(0)),
            path,
            original,
            original_config: config,
            backgrounds,
        })
    }

    fn settings(&self) -> Vec<Setting> {
        use Setting::*;
        let rates = (0..self.config.cycles.len()).map(Rate);
        [Scale, Background, Fps, Blend, Crisp].into_iter().chain(rates).collect()
    }

    /// The name and the value of every setting.
    pub fn rows(&self) -> Vec<(String, String)> {
        let config = &self.config;
        let on_off = |on| if on { "on" } else { "off" }.to_string();
        let row = |setting| match setting {
            Setting::Scale => ("scale".into(), self.scale().1.into()),
            Setting::Background => ("background".into(), self.background_name().into()),
            Setting::Fps => ("fps".into(), config.fps.to_string()),
            Setting::Blend => ("blend".into(), on_off(config.blend)),
            Setting::Crisp => ("crisp".into(), on_off(config.crisp)),
            Setting::Rate(i) => {
                let cycle = &config.cycles[i];
                (part_name(cycle, i), format!("{:.1}", cycle.rate))
            }
        };
        self.settings().into_iter().map(row).collect()
    }

    /// What the selected setting does.
    pub fn help(&self) -> &'static str {
        match self.selected() {
            Some(Setting::Scale) => self.scale().2,
            Some(Setting::Background) => "The color around the picture in contain and integer.",
            Some(Setting::Fps) => "Frames per second.",
            Some(Setting::Blend) => "On for smooth color changes, off for steps.",
            Some(Setting::Crisp) => "On for sharper pixels, off for a softer look and less memory.",
            Some(Setting::Rate(_)) => "How fast this part moves. 0 keeps it still.",
            None => "",
        }
    }

    fn scale(&self) -> (ScaleMode, &'static str, &'static str) {
        let current = SCALES.iter().find(|(mode, ..)| *mode == self.config.scale);
        *current.unwrap_or(&SCALES[0])
    }

    fn background_name(&self) -> &'static str {
        let own = self.config.background;
        let known = self.backgrounds.iter().find(|(color, _)| *color == own);
        known.map_or("custom", |(_, name)| name)
    }

    fn selected(&self) -> Option<Setting> {
        self.settings().get(self.list.selected()?).copied()
    }

    pub fn select(&mut self, index: usize) {
        self.list.select(Some(index.min(self.settings().len() - 1)));
    }

    /// Moves the selected setting one step up or down and saves it.
    pub fn change(&mut self, up: bool) -> Result<()> {
        let Some(setting) = self.selected() else {
            return Ok(());
        };
        let config = &self.config;
        let (key, new) = match setting {
            Setting::Scale => {
                let modes: Vec<_> = SCALES.iter().map(|(mode, ..)| *mode).collect();
                let next = neighbor(&modes, &config.scale, up);
                ("scale", Value::from(SCALES[next].1))
            }
            Setting::Background => {
                let colors: Vec<_> = self.backgrounds.iter().map(|(color, _)| *color).collect();
                let next = colors[neighbor(&colors, &config.background, up)];
                ("background", next.iter().map(|c| i64::from(*c)).collect())
            }
            Setting::Fps => {
                let fps = if up { config.fps + 1 } else { config.fps - 1 };
                // A higher one from the file may go down, but not further up.
                let fps = fps.clamp(1, config.fps.max(MAX_FPS));
                ("fps", i64::from(fps).into())
            }
            Setting::Blend => ("blend", (!config.blend).into()),
            Setting::Crisp => ("crisp", (!config.crisp).into()),
            Setting::Rate(i) => {
                let rate = config.cycles[i].rate;
                let rate = (rate + if up { 0.2 } else { -0.2 }).clamp(0.0, rate.max(MAX_RATE));
                // In tenths, as 2.6 isn't exactly 2.6 in 32 bits.
                ("rate", (f64::from((rate * 10.0).round()) / 10.0).into())
            }
        };

        // Read again every time, so an editor that has it open too doesn't lose its changes.
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => toml::to_string_pretty(&self.config)?,
            Err(e) => return Err(Error::File(self.path.clone(), e)),
        };
        let mut document: DocumentMut = text
            .parse()
            .map_err(|e| Error::Usage(format!("{} is damaged: {e}", self.path.display())))?;
        let table: Option<&mut dyn TableLike> = match setting {
            Setting::Rate(i) => document
                .get_mut("cycles")
                .and_then(|cycles| cycles.get_mut(i))
                .and_then(Item::as_table_like_mut),
            _ => Some(document.as_table_mut()),
        };
        let table = table
            .ok_or_else(|| Error::Usage(format!("{} has changed, open the settings again", self.path.display())))?;
        set(table, key, new);
        let text = document.to_string();
        let config = SceneConfig::from_toml_str(&text)?;
        state::replace_file(&self.path, text.as_bytes())?;
        self.config = config;
        Ok(())
    }

    /// Puts the file back to what it was when the settings opened.
    pub fn undo(&mut self) -> Result<()> {
        match &self.original {
            Some(text) => state::replace_file(&self.path, text.as_bytes())?,
            None => match fs::remove_file(&self.path) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    return Err(Error::Write(self.path.clone(), e));
                }
                _ => {}
            },
        }
        self.config = self.original_config.clone();
        Ok(())
    }
}

/// Sets `key` and keeps the spaces and the comment around the old value.
pub fn set(table: &mut dyn TableLike, key: &str, mut new: Value) {
    if let Some(old) = table.get(key).and_then(Item::as_value) {
        *new.decor_mut() = old.decor().clone();
    }
    match table.get_mut(key) {
        Some(item) => *item = Item::Value(new),
        None => {
            table.insert(key, value(new));
        }
    }
}

/// Position of the next or previous choice, starting over at the ends.
fn neighbor<T: PartialEq>(choices: &[T], current: &T, up: bool) -> usize {
    let at = choices.iter().position(|c| c == current).unwrap_or(0);
    let step = if up { 1 } else { choices.len() - 1 };
    (at + step) % choices.len()
}

/// Average color along the edges of the picture.
fn edge_color(scene: &Scene) -> [u8; 3] {
    let (width, height) = (scene.width as usize, scene.height as usize);
    let rows = (0..width).flat_map(|x| [x, (height - 1) * width + x]);
    let columns = (0..height).flat_map(|y| [y * width, y * width + width - 1]);
    let (mut sum, mut count) = ([0u64; 3], 0);
    for at in rows.chain(columns) {
        let color = scene.base_palette[scene.indices[at] as usize];
        for (total, channel) in sum.iter_mut().zip(color) {
            *total += u64::from(channel);
        }
        count += 1;
    }
    sum.map(|total| (total / count.max(1)) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"# my lake
fps = 24 # smooth enough
scale = "cover"

[[cycles]]
name = "water"
low = 1
high = 8
rate = 2.4 # calm

[[cycles]]
name = "fire"
low = 9
high = 12
rate = 3
"#;

    fn open(name: &str, text: Option<&str>) -> (PathBuf, Settings) {
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let image = dir.join("lake.png");
        let config = image.with_extension("toml");
        let mut scene = cyclorama::demo::generate_demo_scene();
        scene.save(&image, &config).unwrap();
        fs::remove_file(&config).unwrap();
        if let Some(text) = text {
            fs::write(&config, text).unwrap();
            scene = Scene::load(&image, None).unwrap();
        }
        let wallpaper = Wallpaper::new(&image, None).unwrap();
        (config, Settings::open(&wallpaper, &scene).unwrap())
    }

    #[test]
    fn changes_keep_the_rest_of_the_file() {
        let (path, mut settings) = open("cyclorama_test_settings", Some(FILE));
        let mut step = |row: usize, up| {
            settings.select(row);
            settings.change(up).unwrap();
        };
        step(0, true); // scale
        step(2, false); // fps
        step(5, true); // the water
        step(6, false); // the fire
        step(4, true); // crisp, which isn't in the file

        let expected = FILE
            .replace("fps = 24 ", "fps = 23 ")
            .replace("\"cover\"\n", "\"contain\"\ncrisp = false\n")
            .replace("2.4", "2.6")
            .replace("rate = 3\n", "rate = 2.8\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(settings.config, SceneConfig::load(&path).unwrap());

        settings.undo().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), FILE);
        assert_eq!(settings.config, SceneConfig::load(&path).unwrap());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_wallpaper_without_a_file_gets_one() {
        let (path, mut settings) = open("cyclorama_test_settings_new", None);
        let before = settings.config.clone();
        settings.select(3);
        settings.change(true).unwrap();
        let saved = SceneConfig::load(&path).unwrap();
        assert_eq!(saved.cycles, before.cycles);
        assert_ne!(saved.blend, before.blend);

        settings.undo().unwrap();
        assert!(!path.exists());
        assert_eq!(settings.config, before);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn values_stay_in_range() {
        let (path, mut settings) = open("cyclorama_test_settings_range", Some(FILE));
        for (row, value) in [(2, "1"), (5, "0.0")] {
            settings.select(row);
            for _ in 0..70 {
                settings.change(false).unwrap();
            }
            assert_eq!(settings.rows()[row].1, value);
        }
        settings.select(1);
        for _ in 0..settings.backgrounds.len() {
            settings.change(true).unwrap();
        }
        assert_eq!(settings.config.background, [0, 0, 0]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
