//! Makes a new wallpaper from a picture, or changes one, with the help of a chatbot.

use std::fs;
use std::path::{Path, PathBuf};

use cyclorama::bake::{self, grid, Recipe};
use cyclorama::{state, Error, Result, Scene, SceneConfig, Wallpaper};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, ListState, Paragraph, Wrap};
use ratatui::Frame;
use toml_edit::{DocumentMut, Item, Value};

use super::pixels::Pixels;
use super::preview::{Photo, Preview};
use super::settings::set;
use super::{chatbot, describe, library, list, split, with_tilde, Message};

pub struct Create {
    /// The folder that the list shows, or `None` for the new pictures from the usual ones.
    folder: Option<PathBuf>,
    entries: Vec<Entry>,
    list: ListState,
    /// How many rows of the list fit.
    page: usize,
    /// The selected picture, or why it can't be opened.
    photo: Option<std::result::Result<Photo, String>>,
    /// The picture list is open, and not the steps for one of them.
    choosing: bool,
    making: Option<Making>,
    pub message: Option<Message>,
}

#[derive(Debug, Clone, PartialEq)]
enum Entry {
    /// The folder that this one is in.
    Up(PathBuf),
    Folder(PathBuf),
    Picture(PathBuf),
}

/// One picture on its way to become a wallpaper.
struct Making {
    picture: PathBuf,
    grid: PathBuf,
    /// Takes a moment, so it waits until the screen says what happens.
    work: Option<Work>,
    baked: Option<Baked>,
    /// There is something new to save.
    answered: bool,
    /// The wallpaper that the user changes, if it isn't a new one.
    old: Option<Old>,
    problem: Option<Problem>,
    /// What the user has typed so far, while they choose a name.
    name: Option<String>,
}

enum Work {
    Grid,
    Bake(String),
}

struct Old {
    wallpaper: Wallpaper,
    recipe_path: PathBuf,
    background: [u8; 3],
}

struct Baked {
    preview: Preview,
    recipe: String,
}

struct Problem {
    text: String,
    /// Without this, there is a wallpaper, but not a perfect one.
    failed: bool,
    /// The chatbot can do something about it.
    for_chatbot: bool,
}

pub enum Next {
    Stay,
    Close,
    Saved(Wallpaper),
}

impl Create {
    pub fn new() -> Self {
        let mut create = Self {
            folder: None,
            entries: Vec::new(),
            list: ListState::default(),
            page: 1,
            photo: None,
            choosing: true,
            making: None,
            message: None,
        };
        // Where the last picture came from, if that folder is still there.
        let opened = library::last_folder().is_some_and(|folder| create.open(folder, None).is_ok());
        if !opened {
            create.show_new_pictures();
        }
        create
    }

    /// Lists the newest pictures from the folders where they usually are.
    fn show_new_pictures(&mut self) {
        self.folder = None;
        let pictures = library::pictures(&library::picture_dirs());
        self.list_entries(pictures.into_iter().map(Entry::Picture).collect(), 0);
    }

    /// Lists what is in a folder, with `from` selected, or else the first picture.
    fn open(&mut self, folder: PathBuf, from: Option<&Path>) -> Result<()> {
        let folders = library::folders(&folder).map_err(|e| Error::File(folder.clone(), e))?;
        let pictures = library::pictures(std::slice::from_ref(&folder));
        let mut entries: Vec<_> = folder.parent().map(|p| Entry::Up(p.into())).into_iter().collect();
        entries.extend(folders.into_iter().map(Entry::Folder));
        entries.extend(pictures.into_iter().map(Entry::Picture));
        let selected = match from {
            Some(from) => entries.iter().position(|e| matches!(e, Entry::Folder(f) if f == from)),
            None => entries.iter().position(|e| matches!(e, Entry::Picture(_))),
        };
        self.folder = Some(folder);
        self.list_entries(entries, selected.unwrap_or(0));
        Ok(())
    }

    /// The same, but tells the user if it doesn't work.
    fn open_folder(&mut self, folder: PathBuf, from: Option<&Path>) {
        if let Err(e) = self.open(folder, from) {
            self.message = Some(Message::Error(e.to_string()));
        }
    }

    fn list_entries(&mut self, entries: Vec<Entry>, selected: usize) {
        self.list = ListState::default().with_selected((!entries.is_empty()).then_some(selected));
        self.entries = entries;
        self.photo = None;
    }

    fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.list.selected()?)
    }

    fn picture(&self) -> Option<&PathBuf> {
        match self.selected()? {
            Entry::Picture(picture) => Some(picture),
            _ => None,
        }
    }

    fn go_up(&mut self) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        if let Some(parent) = folder.parent() {
            self.open_folder(parent.into(), Some(&folder));
        }
    }

    /// From the new pictures to the folder of the selected one, or back.
    fn switch_list(&mut self) {
        if self.folder.is_some() {
            return self.show_new_pictures();
        }
        let folder = self.picture().and_then(|p| Some(p.parent()?.to_path_buf()));
        let home = || std::env::var_os("HOME").map(PathBuf::from);
        if let Some(folder) = folder.or_else(home) {
            self.open_folder(folder, None);
        }
    }

    pub fn use_dropped(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.open_folder(path, None);
        } else {
            self.use_picture(path);
        }
    }

    /// Goes on with a picture that isn't in the list.
    fn use_picture(&mut self, picture: PathBuf) {
        self.show_new_pictures();
        let mut entries = std::mem::take(&mut self.entries);
        let picture = Entry::Picture(picture);
        entries.retain(|e| *e != picture);
        entries.insert(0, picture);
        self.list_entries(entries, 0);
        self.choosing = true;
        self.load_photo();
        self.start_making();
    }

    pub fn load_photo(&mut self) {
        let baked = self.making.as_ref().is_some_and(|m| m.baked.is_some());
        if self.photo.is_none() && (self.choosing || !baked) {
            self.photo = self.picture().map(|p| Photo::load(p).map_err(|e| e.to_string()));
        }
    }

    pub fn preview(&mut self) -> Option<&mut Preview> {
        if self.choosing {
            return None;
        }
        Some(&mut self.making.as_mut()?.baked.as_mut()?.preview)
    }

    fn select(&mut self, index: usize) {
        let index = index.min(self.entries.len().saturating_sub(1));
        if !self.entries.is_empty() && self.list.selected() != Some(index) {
            self.list.select(Some(index));
            self.photo = None;
        }
    }

    fn start_making(&mut self) {
        self.load_photo();
        let (Some(picture), Some(Ok(_))) = (self.picture().cloned(), &self.photo) else {
            return;
        };
        let Some(dir) = state::cache_dir() else {
            self.message = Some(Message::Error("neither XDG_CACHE_HOME nor HOME is set".into()));
            return;
        };
        self.choosing = false;
        // Still there if the user only had a look at the list.
        if self.making.as_ref().is_some_and(|m| m.picture == picture) {
            return;
        }
        library::remember_folder(self.folder.as_deref());
        self.making = Some(Making {
            picture,
            grid: dir.join("grid.png"),
            work: Some(Work::Grid),
            baked: None,
            answered: false,
            old: None,
            problem: None,
            name: None,
        });
    }

    /// Starts with a finished wallpaper and the recipe it was made with.
    pub fn change(wallpaper: &Wallpaper, scene: &Scene) -> Result<Self> {
        let name = library::name(wallpaper);
        let missing = |what| Error::Usage(format!("{name} can't be changed, as its {what} missing."));
        let (picture, recipe_path) = match library::sources(wallpaper) {
            (Some(picture), Some(recipe)) => (picture, recipe),
            (None, Some(_)) => return Err(missing("original picture is")),
            (Some(_), None) => return Err(missing("recipe is")),
            (None, None) => return Err(missing("original picture and recipe are")),
        };
        let text = fs::read_to_string(&recipe_path).map_err(|e| Error::File(recipe_path.clone(), e))?;
        let recipe = with_settings(&text, &scene.config)
            .map_err(|_| Error::Usage(format!("The recipe of {name} has a mistake, so it can't be changed.")))?;
        let dir = state::cache_dir()
            .ok_or_else(|| Error::Usage("neither XDG_CACHE_HOME nor HOME is set".into()))?;
        Ok(Self {
            list: ListState::default().with_selected(Some(0)),
            page: 1,
            folder: None,
            entries: vec![Entry::Picture(picture.clone())],
            photo: None,
            choosing: false,
            making: Some(Making {
                picture,
                grid: dir.join("grid.png"),
                work: Some(Work::Grid),
                baked: Some(Baked { preview: Preview::new(scene.clone()), recipe }),
                answered: false,
                old: Some(Old {
                    wallpaper: wallpaper.clone(),
                    recipe_path,
                    background: scene.config.background,
                }),
                problem: None,
                name: None,
            }),
            message: None,
        })
    }

    pub fn is_typing(&self) -> bool {
        !self.choosing && self.making.as_ref().is_some_and(|m| m.name.is_some())
    }

    pub fn handle_paste(&mut self, text: &str) {
        self.message = None;
        let Some(making) = self.making.as_mut().filter(|_| !self.choosing) else {
            match chatbot::dropped_path(text) {
                Some(path) => self.use_dropped(path),
                None => self.message = Some(Message::Error("That isn't a file or a folder.".into())),
            }
            return;
        };
        if let Some(name) = &mut making.name {
            name.extend(text.trim().chars().take_while(|c| !c.is_control()));
        } else if let Some(recipe) = chatbot::find_recipe(text) {
            making.work = Some(Work::Bake(recipe));
            self.message = Some(Message::Info("Making the wallpaper...".into()));
        } else {
            let text = "There's no recipe in what you pasted. Copy the chatbot's whole answer.";
            self.message = Some(Message::Error(text.into()));
        }
    }

    /// Does what takes a moment. Returns `false` if there was nothing to do.
    pub fn work(&mut self) -> bool {
        let Some(making) = &mut self.making else {
            return false;
        };
        match making.work.take() {
            None => return false,
            Some(Work::Grid) => {
                if let Err(e) = grid::write_grid_overlay(&making.picture, &making.grid) {
                    self.message = Some(Message::Error(format!("can't draw the grid: {e}")));
                }
            }
            Some(Work::Bake(recipe)) => {
                self.message = None;
                making.bake(recipe.trim_end().to_string() + "\n");
            }
        }
        true
    }

    pub fn handle_key(&mut self, code: KeyCode) -> Next {
        self.message = None;
        if self.choosing {
            let row = self.list.selected().unwrap_or(0);
            if let Some(row) = list::target(code, row, self.page) {
                self.select(row);
                return Next::Stay;
            }
            match code {
                KeyCode::Esc => return Next::Close,
                KeyCode::Char('f') => self.switch_list(),
                KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => self.go_up(),
                KeyCode::Enter => match self.selected().cloned() {
                    Some(Entry::Up(_)) => self.go_up(),
                    Some(Entry::Folder(folder)) => self.open_folder(folder, None),
                    _ => self.start_making(),
                },
                _ => {}
            }
            return Next::Stay;
        }
        let Some(making) = &mut self.making else {
            return Next::Close;
        };
        if let Some(name) = &mut making.name {
            match code {
                KeyCode::Esc => making.name = None,
                KeyCode::Backspace => {
                    name.pop();
                }
                KeyCode::Char(c) => name.push(c),
                KeyCode::Enter => match making.save() {
                    Ok(wallpaper) => return Next::Saved(wallpaper),
                    Err(e) => self.message = Some(Message::Error(e.to_string())),
                },
                _ => {}
            }
            return Next::Stay;
        }
        match code {
            KeyCode::Esc if making.old.is_some() => return Next::Close,
            KeyCode::Esc => self.choosing = true,
            KeyCode::Char('g') => self.message = Some(making.copy_grid()),
            KeyCode::Char('p') => {
                self.message = Some(copied(&making.prompt(), "the prompt"));
            }
            KeyCode::Char('c') => {
                if let Some(problem) = making.problem.as_ref().filter(|p| p.for_chatbot) {
                    let text = format!(
                        "{}\n\nPlease correct this and give me the whole recipe again.",
                        problem.text
                    );
                    self.message = Some(copied(&text, "the message"));
                }
            }
            KeyCode::Enter if making.answered => {
                making.name = Some(match &making.old {
                    Some(old) => library::name(&old.wallpaper),
                    None => free_name(&making.picture),
                });
            }
            _ => {}
        }
        Next::Stay
    }

    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        let Some(making) = self.making.as_ref().filter(|_| !self.choosing) else {
            let mut keys = vec![("↑↓", "choose")];
            keys.push(("Enter", if self.picture().is_some() { "use" } else { "open" }));
            if self.folder.is_some() {
                keys.extend([("←", "folder above"), ("f", "newest")]);
            } else {
                keys.push(("f", "folders"));
            }
            keys.push(("Esc", "back"));
            return keys;
        };
        if making.name.is_some() {
            return vec![("Enter", "save"), ("Esc", "back")];
        }
        let mut keys = vec![("g", "copy picture"), ("p", "copy prompt")];
        if making.problem.as_ref().is_some_and(|p| p.for_chatbot) {
            keys.push(("c", "copy problem"));
        }
        if making.answered {
            keys.push(("Enter", "save"));
        }
        if making.baked.is_some() {
            keys.push(("m", "mark"));
        }
        keys.push(("Esc", "back"));
        keys
    }

    /// What to do here, as long as there is no other message.
    pub fn help(&self) -> &'static str {
        if self.choosing {
            "You can also drop a picture or a folder on this window."
        } else {
            ""
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, marked: bool, pixels: &Pixels) {
        let making = self.making.as_ref().filter(|_| !self.choosing);
        let right = match making {
            Some(making) => {
                let text = making.text();
                let rows = |width: u16| {
                    let width = usize::from(width).max(1);
                    // Whole words go to the next line, so some lines take more than they fill.
                    let rows = |l: &Line| l.width().div_ceil(width).max(1) + l.width() / (width * 3);
                    text.iter().map(rows).sum::<usize>() as u16
                };
                let [left, right] = split(area, 46, area.width / 2, rows(area.width.saturating_sub(2)));
                let text = Paragraph::new(text)
                    .wrap(Wrap { trim: false })
                    .block(Block::bordered().title(match &making.old {
                        Some(old) => format!(" Change {} ", library::name(&old.wallpaper)),
                        None => " New wallpaper ".into(),
                    }));
                frame.render_widget(text, left);
                right
            }
            None => {
                let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let line = |entry: &Entry| match entry {
                    Entry::Up(_) => Line::raw("../").fg(Color::Cyan),
                    Entry::Folder(folder) => Line::raw(name(folder) + "/").fg(Color::Cyan),
                    Entry::Picture(picture) => Line::raw(name(picture)),
                };
                let names: Vec<_> = self.entries.iter().map(line).collect();
                // The borders and the arrow take 4.
                let longest = names.iter().map(Line::width).max().unwrap_or(0).max(22) + 4;
                let rows = names.len() as u16;
                let [left, right] = split(area, longest as u16, area.width / 3, rows);
                self.page = list::draw(frame, left, " Choose a picture ", names, &mut self.list);
                right
            }
        };

        let baked = making.and_then(|m| m.baked.as_ref());
        let folder = match self.selected() {
            Some(Entry::Picture(picture)) => picture.parent(),
            _ => self.folder.as_deref(),
        };
        let folder = folder.map(with_tilde).unwrap_or_default();
        let (title, bottom) = match (baked, &self.photo) {
            (Some(baked), _) => (" Preview ", describe(&baked.preview.scene)),
            (None, Some(Ok(photo))) => {
                let (width, height) = photo.size;
                (" Picture ", format!("{width} x {height}, in {folder}"))
            }
            _ => (" Picture ", folder),
        };
        let mut block = Block::bordered().title(title);
        if !bottom.is_empty() {
            block = block.title_bottom(format!(" {bottom} "));
        }
        let inside = block.inner(right);
        frame.render_widget(block, right);
        match (baked, &self.photo) {
            (Some(baked), _) if marked => baked.preview.draw_marked(frame, inside, pixels),
            (Some(baked), _) => baked.preview.draw(frame, inside, pixels),
            (None, Some(Ok(photo))) => photo.draw(frame, inside, pixels),
            (None, Some(Err(e))) => {
                let text = Paragraph::new(format!("This picture doesn't work.\n\n{e}"));
                frame.render_widget(text.wrap(Wrap { trim: false }).fg(Color::Red), inside);
            }
            (None, None) => {
                let text = match self.selected() {
                    Some(Entry::Up(folder) | Entry::Folder(folder)) => {
                        let open = format!("Press Enter to open {}", with_tilde(folder));
                        match (&self.folder, self.entries.len()) {
                            (Some(empty), 1) => format!("No pictures in {}.\n\n{open}", with_tilde(empty)),
                            _ => open,
                        }
                    }
                    _ => {
                        let dirs: Vec<_> = library::picture_dirs().iter().map(|d| with_tilde(d)).collect();
                        format!(
                            "No pictures in {}.\n\nPress f to look in another folder, or drop a picture on this window.",
                            dirs.join(", ")
                        )
                    }
                };
                let text = Paragraph::new(text).wrap(Wrap { trim: true }).centered();
                frame.render_widget(text, inside);
            }
        }
    }
}

impl Making {
    fn bake(&mut self, recipe: String) {
        let baked = toml::from_str::<Recipe>(&recipe)
            .map_err(Error::from)
            .and_then(|parsed| bake::bake_scene_from_recipe(&self.picture, &parsed));
        match baked {
            Ok(mut scene) => {
                if let Some(old) = &self.old {
                    // Recipes don't have this one.
                    scene.config.background = old.background;
                }
                self.answered = true;
                self.problem = still_parts(&scene);
                self.baked = Some(Baked { preview: Preview::new(scene), recipe });
            }
            Err(e) => {
                self.problem = Some(Problem {
                    text: format!("The recipe has a mistake:\n\n{e}"),
                    failed: true,
                    // It can't do anything about a file that has gone away.
                    for_chatbot: matches!(e, Error::TomlDe(_) | Error::InvalidScene(_)),
                });
            }
        }
    }

    fn copy_grid(&self) -> Message {
        match chatbot::copy_picture(&self.grid) {
            Ok(true) => Message::Info("Copied the picture. Paste it in the chat.".into()),
            Ok(false) => Message::Error("Install wl-clipboard to copy it, or upload the file.".into()),
            Err(e) => Message::Error(format!("can't copy the picture: {e}")),
        }
    }

    fn save(&self) -> Result<Wallpaper> {
        let (Some(baked), Some(name)) = (&self.baked, &self.name) else {
            return Err(Error::Usage("There's nothing to save yet.".into()));
        };
        let dir = state::library_dir()
            .ok_or_else(|| Error::Usage("neither XDG_DATA_HOME nor HOME is set".into()))?;
        match &self.old {
            Some(old) if self.replaces_old() => {
                let scene = &baked.preview.scene;
                scene.save(&old.wallpaper.image, &old.wallpaper.config_path())?;
                state::replace_file(&old.recipe_path, baked.recipe.as_bytes())?;
                Ok(old.wallpaper.clone())
            }
            _ => save_in(&dir, name, &self.picture, baked),
        }
    }

    fn replaces_old(&self) -> bool {
        match (&self.old, &self.name) {
            (Some(old), Some(name)) => name.trim() == library::name(&old.wallpaper),
            _ => false,
        }
    }

    /// Has the current recipe in it if there is one, so it also works in a new chat.
    fn prompt(&self) -> String {
        let prompt = chatbot::prompt();
        match &self.baked {
            Some(baked) => format!(
                "{prompt}\n\n### Current recipe\nThis picture already has the recipe below. Change only what I ask for, and give me the whole recipe.\n\n```toml\n{}\n```\n\nWhat I want to change: ",
                baked.recipe.trim()
            ),
            None => prompt,
        }
    }

    fn text(&self) -> Vec<Line<'static>> {
        if let Some(name) = &self.name {
            let mut lines = vec![
                Line::raw("Give the wallpaper a name:"),
                Line::raw(""),
                Line::from(vec![name.clone().bold(), "█".into()]),
            ];
            if self.old.is_some() {
                lines.push(Line::raw(""));
                lines.push(Line::raw(if self.replaces_old() {
                    "This replaces the old one. Give it another name to keep both."
                } else {
                    "This keeps the old one."
                }));
            }
            return lines;
        }
        let mut lines = Vec::new();
        if let Some(problem) = &self.problem {
            lines.extend(problem.text.lines().map(|l| Line::raw(l.to_string()).fg(Color::Red)));
            lines.push(Line::raw(""));
            if problem.for_chatbot {
                lines.push(Line::raw(
                    "Press c to copy this for the chatbot. Then paste its new answer here.",
                ));
                lines.push(Line::raw(""));
            }
        }
        if self.answered {
            lines.push(Line::raw(match &self.problem {
                Some(problem) if problem.failed => {
                    "The preview still shows the answer before this one. Press Enter to save that."
                }
                _ => "This is your wallpaper. Press Enter to save it.",
            }));
            lines.push(Line::raw(""));
            lines.push(Line::raw(
                "Do you want something else? Ask the chatbot, and paste its new answer here.",
            ));
        } else if self.problem.is_none() {
            let steps = match &self.old {
                Some(_) => [
                    "1. Open an AI chatbot that can read images.",
                    "2. Press g and paste the picture in the chat.",
                    "3. Press p and paste the prompt in the same message. It has the recipe of this wallpaper in it.",
                    "4. Write what you want to change, such as \"make the smoke slower\". Press m to see the names of the parts.",
                    "5. Copy the whole answer and paste it here, usually with Ctrl+Shift+V.",
                    "",
                ]
                .to_vec(),
                None => [
                    "1. Open an AI chatbot that can read images.",
                    "2. Press g and paste the picture in the chat. The grid helps the chatbot find its way.",
                    "3. Press p and paste the prompt in the same message.",
                    "4. Copy the whole answer and paste it here, usually with Ctrl+Shift+V.",
                    "",
                ]
                .to_vec(),
            };
            lines.extend(steps.into_iter().map(Line::raw));
            lines.push(Line::raw(format!(
                "If the picture can't be pasted, upload {}",
                with_tilde(&self.grid)
            )));
        }
        lines
    }
}

fn copied(text: &str, what: &str) -> Message {
    match chatbot::copy_text(text) {
        Ok(true) => Message::Info(format!("Copied {what}. Paste it in the chat.")),
        Ok(false) => Message::Info(format!(
            "Copied {what}. If you can't paste it, install wl-clipboard."
        )),
        Err(e) => Message::Error(format!("can't copy {what}: {e}")),
    }
}

/// Parts that the chatbot meant to move, but that no pixel belongs to.
fn still_parts(scene: &Scene) -> Option<Problem> {
    let names: Vec<_> = scene.unused_cycles().iter().map(|c| c.name.clone()).collect();
    (!names.is_empty()).then(|| Problem {
        text: format!(
            "These zones move nothing: {}. Either no pixels match their shape and filter, or a later zone covers them.",
            names.join(", ")
        ),
        failed: false,
        for_chatbot: true,
    })
}

/// The recipe with what the user has set since then, so "slower" means slower than it is now.
fn with_settings(text: &str, config: &SceneConfig) -> Result<String> {
    let recipe: Recipe = toml::from_str(text)?;
    let mut document: DocumentMut = text.parse().map_err(|e| Error::Usage(format!("{e}")))?;
    // The word for it in the file.
    fn word(value: impl serde::Serialize) -> Result<Value> {
        let word = toml::Value::try_from(value)?;
        Ok(word.as_str().unwrap_or_default().into())
    }

    let output = &recipe.output;
    let mut changed: Vec<(&str, Value)> = Vec::new();
    if output.fps != config.fps {
        changed.push(("fps", i64::from(config.fps).into()));
    }
    if output.blend != config.blend {
        changed.push(("blend", config.blend.into()));
    }
    if output.scale != config.scale {
        changed.push(("scale", word(config.scale)?));
    }
    if output.crisp != config.crisp {
        changed.push(("crisp", config.crisp.into()));
    }
    if !changed.is_empty() {
        let table = document.entry("output").or_insert(toml_edit::table());
        if let Some(table) = table.as_table_like_mut() {
            for (key, value) in changed {
                set(table, key, value);
            }
        }
    }

    for (i, zone) in recipe.zones.iter().enumerate() {
        let Some(cycle) = config.cycles.iter().find(|c| c.name == zone.name) else {
            continue;
        };
        let table = document.get_mut("zones").and_then(|z| z.get_mut(i));
        let Some(table) = table.and_then(Item::as_table_like_mut) else {
            continue;
        };
        if cycle.rate != zone.rate {
            // By way of text, as 2.6 isn't exactly 2.6 in 32 bits.
            let rate = cycle.rate.to_string().parse().unwrap_or(f64::from(cycle.rate));
            set(table, "rate", rate.into());
        }
        if cycle.mode != zone.mode {
            set(table, "mode", word(cycle.mode)?);
        }
    }
    Ok(document.to_string())
}

/// The files of a wallpaper: the picture, its config, the original and the recipe.
pub fn files(dir: &Path, name: &str, original: &Path) -> [PathBuf; 4] {
    // Not `with_extension`, which would cut a name like "lake 1.5" short.
    let extension = original.extension().unwrap_or_default().to_string_lossy();
    [
        dir.join(format!("{name}.png")),
        dir.join(format!("{name}.toml")),
        dir.join("originals").join(format!("{name}.{extension}")),
        dir.join("recipes").join(format!("{name}.toml")),
    ]
}

/// The name of the picture, with a number if there already is a wallpaper with that name.
fn free_name(picture: &Path) -> String {
    let name = picture.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let Some(dir) = state::library_dir() else {
        return name;
    };
    let is_free = |name: &String| !files(&dir, name, picture).iter().any(|f| f.exists());
    let numbered = (2..100).map(|n| format!("{name} {n}"));
    let free = std::iter::once(name.clone()).chain(numbered).find(is_free);
    free.unwrap_or(name)
}

fn save_in(dir: &Path, name: &str, picture: &Path, baked: &Baked) -> Result<Wallpaper> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') || name.contains('/') {
        let text = "A name can't be empty, start with a dot or have a slash in it.";
        return Err(Error::Usage(text.into()));
    }
    let files = files(dir, name, picture);
    if files.iter().any(|f| f.exists()) {
        return Err(Error::Usage(format!("There already is a wallpaper called {name}.")));
    }
    let [image, config, original, recipe] = &files;
    let save = || -> Result<Wallpaper> {
        for folder in [original, recipe].iter().filter_map(|f| f.parent()) {
            fs::create_dir_all(folder).map_err(|e| Error::Write(folder.into(), e))?;
        }
        // Kept, so the wallpaper can be made again with another recipe.
        fs::copy(picture, original).map_err(|e| Error::Write(original.clone(), e))?;
        fs::write(recipe, &baked.recipe).map_err(|e| Error::Write(recipe.clone(), e))?;
        baked.preview.scene.save(image, config)?;
        Wallpaper::new(image, None)
    };
    save().inspect_err(|_| {
        // None of them existed before, and half a wallpaper is of no use.
        for file in &files {
            let _ = fs::remove_file(file);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECIPE: &str = "[output]\nwidth = 64\n\n[[zones]]\nname = \"sea\"\nshape = { type = \"full\" }\npattern = \"wave_h\"\n";

    #[test]
    fn the_window_can_be_tiny() {
        let (dir, making) = making("cyclorama_test_tiny");
        let mut create = Create {
            folder: None,
            entries: Vec::new(),
            list: ListState::default(),
            page: 1,
            photo: None,
            choosing: false,
            making: Some(making),
            message: None,
        };
        let pixels = Pixels::default();
        for (width, height) in [(0, 9), (1, 9), (2, 9), (3, 9), (1, 1), (80, 1), (80, 0)] {
            let backend = ratatui::backend::TestBackend::new(width, height);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal.draw(|frame| create.draw(frame, frame.area(), false, &pixels)).unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn making(name: &str) -> (PathBuf, Making) {
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("sea 1.5.png");
        image::RgbImage::from_fn(64, 40, |x, y| image::Rgb([x as u8, y as u8, 200]))
            .save(&picture)
            .unwrap();
        let making = Making {
            picture,
            grid: dir.join("grid.png"),
            work: None,
            baked: None,
            answered: false,
            old: None,
            problem: None,
            name: None,
        };
        (dir, making)
    }

    #[test]
    fn a_wallpaper_is_saved_with_its_sources() {
        let (dir, mut making) = making("cyclorama_test_create");
        making.bake(RECIPE.into());
        assert!(making.problem.is_none());
        let baked = making.baked.as_ref().unwrap();
        let library = dir.join("library");

        for name in ["", " ", ".hidden", "../up"] {
            assert!(save_in(&library, name, &making.picture, baked).is_err(), "{name}");
        }
        let saved = save_in(&library, " sea 1.5 ", &making.picture, baked).unwrap();
        assert_eq!(saved.image, library.join("sea 1.5.png"));
        let config = saved.load().unwrap().config;
        assert_eq!(config.cycles[0].name, "sea");
        // Sharp pixels, unless the recipe asks for the softer look.
        assert!(config.crisp);
        let copy = fs::read(library.join("originals/sea 1.5.png")).unwrap();
        assert_eq!(copy, fs::read(&making.picture).unwrap());
        assert_eq!(fs::read_to_string(library.join("recipes/sea 1.5.toml")).unwrap(), RECIPE);

        // Never over another one.
        assert!(save_in(&library, "sea 1.5", &making.picture, baked).is_err());
        assert!(saved.load().is_ok());

        // Nothing stays behind if it doesn't work.
        let gone = dir.join("gone.png");
        assert!(save_in(&library, "gone", &gone, baked).is_err());
        assert!(!files(&library, "gone", &gone).iter().any(|f| f.exists()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_can_come_from_any_folder() {
        let (dir, making) = making("cyclorama_test_create_folders");
        let deep = dir.join("Trips/2026");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(dir.join(".hidden")).unwrap();
        fs::create_dir_all(dir.join("art")).unwrap();
        let mut create = Create {
            folder: None,
            entries: Vec::new(),
            list: ListState::default(),
            page: 1,
            photo: None,
            choosing: true,
            making: None,
            message: None,
        };
        let folder = |name| Entry::Folder(dir.join(name));

        // The first picture is selected, below the folders.
        create.use_dropped(dir.clone());
        let up = Entry::Up(dir.parent().unwrap().into());
        assert_eq!(create.entries, [up, folder("art"), folder("Trips"), Entry::Picture(making.picture.clone())]);
        assert_eq!(create.picture(), Some(&making.picture));

        create.handle_key(KeyCode::Up);
        create.handle_key(KeyCode::Enter);
        assert_eq!(create.folder, Some(dir.join("Trips")));
        create.handle_key(KeyCode::Down);
        create.handle_key(KeyCode::Enter);
        assert_eq!((&create.folder, create.entries.len()), (&Some(deep), 1));

        // The way back selects the folder that the user comes from.
        create.handle_key(KeyCode::Enter);
        create.handle_key(KeyCode::Backspace);
        assert_eq!(create.selected(), Some(&folder("Trips")));

        // One that has gone away changes nothing but the message.
        fs::remove_dir_all(dir.join("Trips")).unwrap();
        create.handle_key(KeyCode::Enter);
        assert_eq!(create.folder, Some(dir.clone()));
        assert!(matches!(create.message, Some(Message::Error(_))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mistakes_go_back_to_the_chatbot() {
        let (dir, mut making) = making("cyclorama_test_create_mistakes");
        making.bake(RECIPE.replace("wave_h", "wavy"));
        assert!(making.baked.is_none());
        let problem = making.problem.take().unwrap();
        assert!(problem.for_chatbot && problem.text.contains("wavy"), "{}", problem.text);

        // Covered by the second one.
        making.bake(format!("{RECIPE}\n{}", &RECIPE[RECIPE.find("[[").unwrap()..].replace("sea", "sky")));
        assert!(making.baked.is_some());
        assert!(making.problem.as_ref().unwrap().text.contains("nothing: sea."));

        // The good one stays when the next one is wrong.
        making.bake("[[zones]]".into());
        assert!(making.baked.is_some() && making.problem.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changed_wallpaper_keeps_its_settings() {
        let (dir, mut first) = making("cyclorama_test_create_change");
        let two = format!("{RECIPE}rate = 4.0\n\n[[zones]]\nname = \"sky\"\nshape = {{ type = \"rect\", x = 0, y = 0, w = 1, h = 0.5 }}\nrate = 2.0\n");
        first.bake(two.clone());
        let library = dir.join("library");
        let baked = first.baked.as_mut().unwrap();
        let wallpaper = save_in(&library, "sea", &first.picture, baked).unwrap();

        // The user's own settings.
        let mut scene = wallpaper.load().unwrap();
        scene.config.crisp = false;
        scene.config.background = [1, 2, 3];
        scene.config.cycles[0].rate = 1.0;
        scene.config.cycles[1].rate = 1.0;
        scene.save(&wallpaper.image, &wallpaper.config_path()).unwrap();

        let mut change = Create::change(&wallpaper, &scene).unwrap();
        let making = change.making.as_mut().unwrap();
        // The chatbot gets the recipe as it is now, and changes one thing.
        let recipe = making.baked.as_ref().unwrap().recipe.clone();
        let now = two.replace("width = 64\n", "width = 64\ncrisp = false\n").replace("4.0", "1.0");
        assert_eq!(recipe, now.replace("2.0", "1.0"));
        assert!(making.prompt().contains(recipe.trim()));
        making.bake(now.replace("2.0", "3.0"));
        making.name = Some("sea".into());
        assert_eq!(making.save().unwrap(), wallpaper);

        let config = wallpaper.load().unwrap().config;
        assert!(!config.crisp);
        assert_eq!(config.background, [1, 2, 3]);
        let rates: Vec<_> = config.cycles.iter().map(|c| c.rate).collect();
        assert_eq!(rates, [1.0, 3.0]);
        let recipe = fs::read_to_string(library.join("recipes/sea.toml")).unwrap();
        assert!(recipe.contains("rate = 3.0"));

        fs::remove_file(library.join("originals/sea.png")).unwrap();
        let error = Create::change(&wallpaper, &scene).err().unwrap().to_string();
        assert_eq!(error, "sea can't be changed, as its original picture is missing.");
        let _ = fs::remove_dir_all(&dir);
    }
}
