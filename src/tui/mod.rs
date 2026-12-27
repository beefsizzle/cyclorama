//! The list of wallpapers that `cyclorama` opens without a command.

mod chatbot;
mod create;
mod examples;
mod library;
mod list;
mod pixels;
mod preview;
mod settings;

use std::env;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use cyclorama::control::{self, Answer, Request};
use cyclorama::{state, Error, Overrides, Result, Scene, Wallpaper};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::crossterm::{execute, queue};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, ListState, Paragraph, Wrap};
use ratatui::Frame;

use self::create::{Create, Next};
use self::pixels::Pixels;
use self::preview::Preview;
use self::settings::Settings;

pub fn run() -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let mut app = App::new(Pixels::new());
    // Pasted text arrives in one piece, instead of as keys.
    let _ = execute!(io::stdout(), EnableBracketedPaste);
    let result = app.run(&mut terminal);
    app.pixels.close();
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    result
}

struct App {
    wallpapers: Vec<Wallpaper>,
    list: ListState,
    /// How many rows of the list fit.
    page: usize,
    /// The selected wallpaper, or why it can't be shown.
    preview: Option<std::result::Result<Preview, String>>,
    /// Open while the user changes the selected wallpaper.
    settings: Option<Settings>,
    /// Open while the user makes a new wallpaper.
    create: Option<Create>,
    /// The preview shows which parts move, instead of the picture.
    marked: bool,
    /// The wallpaper on the screen still has to load its new settings.
    reload: bool,
    /// The wallpaper on the screen right now.
    showing: Option<Wallpaper>,
    message: Option<Message>,
    /// The wallpaper's process, if it was started from here.
    child: Option<Child>,
    pixels: Pixels,
    quit: bool,
}

enum Message {
    Info(String),
    Error(String),
}

impl App {
    fn new(pixels: Pixels) -> Self {
        let (showing, mut message) = match ask(&Request::Status) {
            Ok(Answer::Done(showing)) => (showing, None),
            Ok(Answer::NotRunning) => (None, None),
            Err(e) => (None, Some(Message::Error(e.to_string()))),
        };
        let last = Wallpaper::last().unwrap_or_else(|e| {
            message = Some(Message::Error(e.to_string()));
            None
        });
        if let Some(Err(e)) = state::library_dir().map(|dir| examples::start_library(&dir)) {
            message = Some(Message::Error(e.to_string()));
        }

        // The one on the screen first, as it may have a config of its own.
        let known: Vec<_> = showing.iter().chain(&last).cloned().collect();
        let mut dirs: Vec<_> = known
            .iter()
            .filter_map(|w| Some(w.image.parent()?.to_path_buf()))
            .collect();
        dirs.extend(state::library_dir());
        dirs.extend(env::current_dir());
        let wallpapers = library::find(&dirs, &known);

        let selected = known
            .first()
            .and_then(|first| wallpapers.iter().position(|w| w.image == first.image));
        let mut app = Self {
            list: ListState::default(),
            page: 1,
            wallpapers,
            preview: None,
            settings: None,
            create: None,
            marked: false,
            reload: false,
            showing,
            message,
            child: None,
            pixels,
            quit: false,
        };
        app.select(selected.unwrap_or(0));
        app
    }

    fn run(&mut self, terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
        while !self.quit {
            let drawn = Instant::now();
            if let Some(create) = &mut self.create {
                create.load_photo();
            } else if self.preview.is_none() {
                self.preview = self
                    .selected()
                    .map(|w| Preview::load(w).map_err(|e| e.to_string()));
            }
            let (marked, pixels) = (self.marked, self.pixels.work());
            let frame_time = self.visible_preview().and_then(|preview| {
                preview.step();
                preview.frame_time(pixels).filter(|_| !marked)
            });
            // Text and picture change at the same time.
            queue!(io::stdout(), BeginSynchronizedUpdate)?;
            terminal.draw(|frame| self.draw(frame))?;
            self.pixels.update()?;
            execute!(io::stdout(), EndSynchronizedUpdate)?;
            if self.create.as_mut().is_some_and(Create::work) {
                continue;
            }

            let wait = frame_time.map_or(Duration::from_secs(3600), |t| {
                t.saturating_sub(drawn.elapsed())
            });
            // Everything that is waiting, so a held arrow key doesn't load every picture on the way.
            let mut ready = event::poll(wait)?;
            while ready && !self.quit {
                self.handle(event::read()?);
                ready = event::poll(Duration::ZERO)?;
            }
            if std::mem::take(&mut self.reload) {
                self.reload_wallpaper();
            }
        }
        Ok(())
    }

    fn visible_preview(&mut self) -> Option<&mut Preview> {
        match &mut self.create {
            Some(create) => create.preview(),
            None => self.preview.as_mut()?.as_mut().ok(),
        }
    }

    fn selected(&self) -> Option<&Wallpaper> {
        self.wallpapers.get(self.list.selected()?)
    }

    fn select(&mut self, index: usize) {
        let index = index.min(self.wallpapers.len().saturating_sub(1));
        if !self.wallpapers.is_empty() && self.list.selected() != Some(index) {
            self.list.select(Some(index));
            self.preview = None;
        }
    }

    fn handle(&mut self, event: Event) {
        if let Event::Paste(text) = &event {
            return self.handle_paste(text);
        }
        let Event::Key(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press | KeyEventKind::Repeat,
            ..
        }) = event
        else {
            return;
        };
        if modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            self.quit |= code == KeyCode::Char('c') && modifiers == KeyModifiers::CONTROL;
        } else if code == KeyCode::Char('m') && !self.create.as_ref().is_some_and(Create::is_typing) {
            self.marked ^= self.visible_preview().is_some();
        } else if let Some(create) = &mut self.create {
            match create.handle_key(code) {
                Next::Stay => {}
                Next::Close => self.create = None,
                Next::Saved(wallpaper) => self.add(wallpaper),
            }
        } else if code == KeyCode::Char('q') {
            self.quit = true;
        } else if self.settings.is_some() {
            self.handle_in_settings(code);
        } else {
            self.handle_in_list(code);
        }
    }

    fn handle_paste(&mut self, text: &str) {
        if let Some(create) = &mut self.create {
            create.handle_paste(text);
        } else if self.settings.is_none() {
            // A picture or a folder that was dropped on the list.
            if let Some(path) = chatbot::dropped_path(text) {
                let mut create = Create::new();
                create.use_dropped(path);
                self.create = Some(create);
            }
        }
    }

    /// Shows a wallpaper that was just made or changed.
    fn add(&mut self, wallpaper: Wallpaper) {
        let name = library::name(&wallpaper);
        // Does nothing to the screen if it was a new one.
        self.reload = self.showing.as_ref().is_some_and(|s| s.image == wallpaper.image);
        self.message = Some(Message::Info(if self.reload {
            format!("Saved {name}. It's on your screen now.")
        } else {
            format!("Saved {name}. Press Enter to set it.")
        }));
        self.create = None;
        self.preview = None;
        let image = wallpaper.image.clone();
        self.wallpapers.push(wallpaper);
        self.wallpapers = library::find(&[], &self.wallpapers);
        let index = self.wallpapers.iter().position(|w| w.image == image);
        self.list.select(index);
    }

    fn handle_in_list(&mut self, code: KeyCode) {
        let row = self.list.selected().unwrap_or(0);
        if let Some(row) = list::target(code, row, self.page) {
            return self.select(row);
        }
        match code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Enter => self.set_wallpaper(),
            KeyCode::Char('s') => self.stop_wallpaper(),
            KeyCode::Char('e') => self.open_settings(),
            KeyCode::Char('r') => self.change_wallpaper(),
            KeyCode::Char('n') => {
                self.message = None;
                self.create = Some(Create::new());
            }
            _ => {}
        }
    }

    fn change_wallpaper(&mut self) {
        self.message = None;
        let (Some(wallpaper), Some(Ok(preview))) = (self.selected(), &self.preview) else {
            return;
        };
        match Create::change(wallpaper, &preview.scene) {
            Ok(create) => self.create = Some(create),
            Err(e) => self.message = Some(Message::Error(e.to_string())),
        }
    }

    fn open_settings(&mut self) {
        let Some(wallpaper) = self.selected().cloned() else {
            return;
        };
        self.message = None;
        let Some(Ok(preview)) = &mut self.preview else {
            return;
        };
        match Settings::open(&wallpaper, &preview.scene) {
            Ok(settings) => {
                preview.set_config(settings.config.clone());
                self.settings = Some(settings);
            }
            Err(e) => self.message = Some(Message::Error(e.to_string())),
        }
    }

    fn handle_in_settings(&mut self, code: KeyCode) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        self.message = None;
        let row = settings.list.selected().unwrap_or(0);
        if let Some(row) = list::target(code, row, self.page) {
            return settings.select(row);
        }
        let changed = match code {
            KeyCode::Esc => {
                self.settings = None;
                return;
            }
            KeyCode::Enter => return self.set_wallpaper(),
            KeyCode::Left | KeyCode::Char('h') => settings.change(false),
            KeyCode::Right | KeyCode::Char('l') => settings.change(true),
            KeyCode::Char('u') => settings.undo(),
            _ => return,
        };
        match changed {
            Ok(()) => {
                if let Some(Ok(preview)) = &mut self.preview {
                    preview.set_config(settings.config.clone());
                }
                let shown = self.showing.as_ref();
                self.reload |= shown.is_some_and(|s| s.image == settings.wallpaper.image);
            }
            Err(e) => self.message = Some(Message::Error(e.to_string())),
        }
    }

    fn reload_wallpaper(&mut self) {
        match ask(&Request::Reload) {
            Ok(Answer::Done(_)) => {}
            Ok(Answer::NotRunning) => self.showing = None,
            Err(e) => self.message = Some(Message::Error(e.to_string())),
        }
    }

    fn set_wallpaper(&mut self) {
        let Some(wallpaper) = self.selected().cloned() else {
            return;
        };
        if let Some(Err(_)) = self.preview {
            let text = format!("{} doesn't work, so it wasn't set.", library::name(&wallpaper));
            self.message = Some(Message::Error(text));
            return;
        }
        self.message = Some(match self.show(&wallpaper) {
            Ok(()) => {
                let text = format!("{} is your wallpaper now.", library::name(&wallpaper));
                self.showing = Some(wallpaper);
                Message::Info(text)
            }
            Err(e) => Message::Error(e.to_string()),
        });
    }

    fn show(&mut self, wallpaper: &Wallpaper) -> Result<()> {
        match ask(&Request::Show(wallpaper.clone(), Overrides::default()))? {
            Answer::Done(_) => wallpaper.remember(),
            // The new process remembers it by itself.
            Answer::NotRunning => {
                self.child = Some(start(wallpaper)?);
                Ok(())
            }
        }
    }

    fn stop_wallpaper(&mut self) {
        self.message = Some(match ask(&Request::Stop) {
            Ok(Answer::Done(_)) => {
                self.showing = None;
                if let Some(mut child) = self.child.take() {
                    let _ = child.wait();
                }
                Message::Info("The wallpaper has stopped.".into())
            }
            Ok(Answer::NotRunning) => {
                self.showing = None;
                Message::Info("No wallpaper is running.".into())
            }
            Err(e) => Message::Error(e.to_string()),
        });
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [main, message, keys] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        if let Some(create) = &mut self.create {
            create.draw(frame, main, self.marked, &self.pixels);
        } else {
            self.draw_list(frame, main);
        }

        let (text, help) = match (&self.create, &self.settings) {
            (Some(create), _) => (&create.message, create.help()),
            (None, Some(settings)) => (&self.message, settings.help()),
            (None, None) => (&self.message, ""),
        };
        let text = match text {
            Some(Message::Info(text)) => Line::raw(text),
            Some(Message::Error(text)) => Line::raw(text).fg(Color::Red),
            None => Line::raw(help),
        };
        frame.render_widget(text, message);
        let shortcuts = match (&self.create, &self.settings) {
            (Some(create), _) => create.keys(),
            (None, Some(_)) => vec![
                ("↑↓", "choose"),
                ("←→", "change"),
                ("u", "undo all"),
                ("m", "mark"),
                ("Enter", "set"),
                ("Esc", "back"),
            ],
            (None, None) => vec![
                ("↑↓", "choose"),
                ("Enter", "set"),
                ("n", "new"),
                ("r", "change"),
                ("e", "settings"),
                ("m", "mark"),
                ("s", "stop"),
                ("q", "quit"),
            ],
        };
        let keys_line = Line::from_iter(
            shortcuts
                .iter()
                .flat_map(|(key, what)| [key.bold(), format!(" {what}  ").into()]),
        );
        frame.render_widget(keys_line, keys);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let (title, lines) = match &self.settings {
            Some(settings) => {
                let name = library::name(&settings.wallpaper);
                (format!(" Settings of {name} "), settings_lines(settings))
            }
            None => (" Wallpapers ".into(), self.wallpaper_lines()),
        };
        // The borders and the arrow take 4.
        let longest = lines.iter().map(Line::width).max().unwrap_or(0) + 4;
        let longest = longest.max(Line::raw(&title).width() + 2) as u16;
        let widest = match &self.settings {
            Some(_) => area.width / 2,
            None => area.width / 3,
        };
        let [left, preview] = split(area, longest, widest, lines.len() as u16);

        let selected = match &mut self.settings {
            Some(settings) => &mut settings.list,
            None => &mut self.list,
        };
        self.page = list::draw(frame, left, &title, lines, selected);
        self.draw_preview(frame, preview);
    }

    fn wallpaper_lines(&self) -> Vec<Line<'static>> {
        let line = |wallpaper: &Wallpaper| {
            let on_screen = self.showing.as_ref().is_some_and(|s| s.image == wallpaper.image);
            let dot = if on_screen { "● ".green() } else { "  ".into() };
            Line::from(vec![dot, library::name(wallpaper).into()])
        };
        self.wallpapers.iter().map(line).collect()
    }

    fn draw_preview(&self, frame: &mut Frame, area: Rect) {
        let mut block = Block::bordered().title(" Preview ");
        if let (Some(wallpaper), Some(Ok(preview))) = (self.selected(), &self.preview) {
            let folder = wallpaper.image.parent().unwrap_or(Path::new("/"));
            let about = describe(&preview.scene);
            block = block.title_bottom(format!(" {about}, in {} ", with_tilde(folder)));
        }
        let inside = block.inner(area);
        frame.render_widget(block, area);

        let text = match &self.preview {
            Some(Ok(preview)) if self.marked => return preview.draw_marked(frame, inside, &self.pixels),
            Some(Ok(preview)) => return preview.draw(frame, inside, &self.pixels),
            Some(Err(e)) => {
                let text = Paragraph::new(format!("This wallpaper doesn't work.\n\n{e}"));
                return frame.render_widget(text.wrap(Wrap { trim: false }).fg(Color::Red), inside);
            }
            None => match state::library_dir() {
                Some(dir) => format!(
                    "No wallpapers here yet.\n\nPress n to make your own. You can also put some in {} or open Cyclorama in a folder that has some.",
                    with_tilde(&dir)
                ),
                None => "No wallpapers here yet.".into(),
            },
        };
        let text = Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .alignment(Alignment::Center);
        frame.render_widget(text, inside);
    }
}

/// Splits the screen in two: side by side, unless the preview gets more room below.
fn split(area: Rect, width: u16, widest: u16, rows: u16) -> [Rect; 2] {
    if area.width >= (area.height * 5 / 2).max(60) {
        let width = Constraint::Length(width.clamp(20, widest));
        Layout::horizontal([width, Constraint::Fill(1)]).areas(area)
    } else {
        let height = (rows + 2).clamp(3, (area.height / 2).max(3));
        Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]).areas(area)
    }
}

/// Size and number of moving parts.
fn describe(scene: &Scene) -> String {
    let moving = match scene.config.cycles.len() {
        1 => "1 moving part".into(),
        n => format!("{n} moving parts"),
    };
    format!("{} x {}, {moving}", scene.width, scene.height)
}

/// The names on the left and the values below each other on the right.
fn settings_lines(settings: &Settings) -> Vec<Line<'static>> {
    let rows = settings.rows();
    let longest = rows.iter().map(|(name, _)| Line::raw(name).width()).max();
    let line = |(name, value): (String, String)| {
        let gap = longest.unwrap_or(0) - Line::raw(&name).width() + 2;
        Line::raw(format!("{name}{}{value}", " ".repeat(gap)))
    };
    rows.into_iter().map(line).collect()
}

fn with_tilde(path: &Path) -> String {
    let home = env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).ok().map(|p| Path::new("~").join(p))) {
        Some(short) => short.display().to_string(),
        None => path.display().to_string(),
    }
}

fn ask(request: &Request) -> Result<Answer> {
    let socket = control::socket_path()
        .ok_or_else(|| Error::Usage("XDG_RUNTIME_DIR isn't set, is this a Wayland session?".into()))?;
    control::send(&socket, request)
}

/// Starts the wallpaper as a process of its own and waits until it runs.
fn start(wallpaper: &Wallpaper) -> Result<Child> {
    let dir = state::state_dir()
        .ok_or_else(|| Error::Usage("neither XDG_STATE_HOME nor HOME is set".into()))?;
    fs::create_dir_all(&dir)?;
    let log_path = dir.join("log");
    let log = File::create(&log_path)?;

    let mut command = Command::new(env::current_exe()?);
    command.arg("run").arg("--background").arg(&wallpaper.image);
    if let Some(config) = &wallpaper.config {
        command.arg("--config").arg(config);
    }
    let mut child = command
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            let log = fs::read_to_string(&log_path).unwrap_or_default();
            let reason = log.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it stopped right away");
            let reason = reason.strip_prefix("cyclorama: ").unwrap_or(reason);
            return Err(Error::Usage(reason.into()));
        }
        if ask(&Request::Status)? != Answer::NotRunning {
            return Ok(child);
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(Error::Usage(format!(
        "the wallpaper takes too long to start, see {}",
        with_tilde(&log_path)
    )))
}
