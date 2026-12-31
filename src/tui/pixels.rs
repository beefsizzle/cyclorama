//! Shows pictures with real pixels in terminals that know the Kitty graphics protocol, such as
//! Kitty and Ghostty.

use std::cell::RefCell;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::terminal::window_size;
use ratatui::layout::Rect;
use rustix::event::{poll, PollFd, PollFlags, Timespec};

use super::chatbot::base64;

#[derive(Default)]
pub struct Pixels {
    works: bool,
    /// What the current frame wants to show. The terminal gets it after the text.
    wanted: RefCell<Option<Picture>>,
    shown: Option<Picture>,
    /// The id of the last picture that was shown.
    id: u32,
    /// Goes up with every picture, for the names of the files.
    count: u32,
    /// The last files, which the terminal removes when it has read them.
    sent: Vec<PathBuf>,
}

#[derive(PartialEq)]
struct Picture {
    size: (u32, u32),
    rgb: Vec<u8>,
    area: Rect,
    /// The whole window, as the terminal forgets its pictures when the size changes.
    window: Rect,
}

impl Pixels {
    /// Asks the terminal. This has to come before anything else reads its answers.
    pub fn new() -> Self {
        let mut pixels = Self::default();
        pixels.works = pixels.ask().unwrap_or(false);
        pixels.clean_up();
        pixels
    }

    pub fn work(&self) -> bool {
        self.works
    }

    /// The cells for a picture that is as large as it fits, in the middle of `area`.
    pub fn place(&self, size: (u32, u32), area: Rect) -> Rect {
        fit(size, area, cell_size())
    }

    /// Shows a picture as large as it fits, in the middle of `area`.
    pub fn show(&self, size: (u32, u32), rgb: Vec<u8>, area: Rect, window: Rect) {
        let area = self.place(size, area);
        let picture = Picture { size, rgb, area, window };
        *self.wanted.borrow_mut() = (!area.is_empty()).then_some(picture);
    }

    /// Sends what the last frame wanted, and takes away what it didn't want any more.
    pub fn update(&mut self) -> io::Result<()> {
        self.send(&mut io::stdout().lock())
    }

    fn send(&mut self, out: &mut impl Write) -> io::Result<()> {
        let wanted = self.wanted.take();
        if !self.works || wanted == self.shown {
            return Ok(());
        }
        let old = self.shown.as_ref().map(|_| self.id);
        match wanted {
            Some(picture) => {
                self.wait();
                let file = self.write(&picture.rgb)?;
                // Two that take turns: the new picture is there before the old one goes.
                let id = self.id % 2 + 1;
                let ((width, height), area) = (picture.size, picture.area);
                write!(out, "\x1b[{};{}H", area.y + 1, area.x + 1)?;
                write!(
                    out,
                    "\x1b_Ga=T,q=2,C=1,t=t,f=24,s={width},v={height},c={},r={},i={id};{}\x1b\\",
                    area.width,
                    area.height,
                    base64(file.as_os_str().as_bytes())
                )?;
                self.shown = Some(picture);
                self.id = id;
            }
            None => self.shown = None,
        }
        // The old one goes last, so there is no moment without a picture.
        if let Some(old) = old {
            write!(out, "\x1b_Ga=d,d=I,q=2,i={old}\x1b\\")?;
        }
        out.flush()
    }

    /// Gives the terminal a moment to read the last pictures, so they don't pile up.
    fn wait(&mut self) {
        for _ in 0..20 {
            self.sent.retain(|file| file.exists());
            if self.sent.len() < 2 {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Takes the picture away before the program closes.
    pub fn close(&mut self) {
        self.wanted.take();
        let _ = self.update();
        self.clean_up();
    }

    /// Sends a single pixel and waits for the answer. All terminals answer the second question, so
    /// the ones that don't know the first one cost no time.
    fn ask(&mut self) -> io::Result<bool> {
        let input = io::stdin();
        if !input.is_terminal() || !io::stdout().is_terminal() {
            return Ok(false);
        }
        let file = self.write(&[0; 3])?;
        let mut out = io::stdout().lock();
        let path = base64(file.as_os_str().as_bytes());
        write!(out, "\x1b_Ga=q,t=t,f=24,s=1,v=1,i=1;{path}\x1b\\\x1b[c")?;
        out.flush()?;

        let mut answer = Vec::new();
        let end = Instant::now() + Duration::from_millis(500);
        while !is_complete(&answer) {
            let left = end.saturating_duration_since(Instant::now());
            let left = Timespec { tv_sec: 0, tv_nsec: left.subsec_nanos().into() };
            if poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&left))? == 0 {
                return Ok(false);
            }
            let mut bytes = [0; 256];
            let count = rustix::io::read(&input, &mut bytes)?;
            if count == 0 {
                return Ok(false);
            }
            answer.extend(&bytes[..count]);
        }
        // Without the second part, every frame would leave a file behind.
        Ok(is_yes(&answer) && !file.exists())
    }

    /// The protocol wants this word in the name, before the terminal removes a file.
    fn write(&mut self, rgb: &[u8]) -> io::Result<PathBuf> {
        self.count += 1;
        let memory = Path::new("/dev/shm");
        let dir = if memory.is_dir() { memory.into() } else { env::temp_dir() };
        let name = format!("tty-graphics-protocol-cyclorama-{}-{}", std::process::id(), self.count);
        let file = dir.join(name);
        self.sent.push(file.clone());
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600).open(&file)?.write_all(rgb)?;
        Ok(file)
    }

    fn clean_up(&mut self) {
        for file in self.sent.drain(..) {
            let _ = fs::remove_file(file);
        }
    }
}

/// The answer to the second question is there, such as `ESC [ ? 62 ; 22 c`.
fn is_complete(answer: &[u8]) -> bool {
    let start = answer.windows(3).position(|w| w == b"\x1b[?");
    start.is_some_and(|start| answer[start..].contains(&b'c'))
}

fn is_yes(answer: &[u8]) -> bool {
    answer.windows(9).any(|w| w == b"\x1b_Gi=1;OK")
}

/// Width and height of a character in pixels. Only the shape matters.
fn cell_size() -> (f64, f64) {
    match window_size() {
        Ok(w) if w.width > 0 && w.height > 0 && w.columns > 0 && w.rows > 0 => (
            f64::from(w.width) / f64::from(w.columns),
            f64::from(w.height) / f64::from(w.rows),
        ),
        _ => (1.0, 2.0),
    }
}

fn fit(picture: (u32, u32), area: Rect, cell: (f64, f64)) -> Rect {
    // The size of the picture in cells, before it grows or shrinks.
    let (width, height) = (f64::from(picture.0) / cell.0, f64::from(picture.1) / cell.1);
    let scale = (f64::from(area.width) / width).min(f64::from(area.height) / height);
    let width = ((width * scale).round() as u16).min(area.width);
    let height = ((height * scale).round() as u16).min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape() {
        let area = Rect::new(10, 5, 100, 50);
        assert_eq!(fit((640, 360), area, (10.0, 20.0)), Rect::new(10, 16, 100, 28));
        assert_eq!(fit((300, 600), area, (8.0, 16.0)), Rect::new(35, 5, 50, 50));
        for (width, height) in [(0, 0), (0, 9), (9, 0), (1, 1), (3, 200)] {
            let area = Rect::new(2, 2, width, height);
            assert_eq!(fit((640, 360), area, (9.0, 19.0)).union(area), area);
        }
    }

    #[test]
    fn the_right_picture_goes_after_a_failure() {
        let mut pixels = Pixels { works: true, ..Default::default() };
        let window = Rect::new(0, 0, 20, 10);
        let send = |pixels: &mut Pixels, color: u8| {
            pixels.show((1, 1), vec![color; 3], window, window);
            let mut out = Vec::new();
            pixels.send(&mut out).map(|()| String::from_utf8(out).unwrap())
        };
        let first = send(&mut pixels, 1).unwrap();
        assert!(first.contains(",i=1;") && !first.contains("a=d"), "{first:?}");
        let second = send(&mut pixels, 2).unwrap();
        assert!(second.contains(",i=2;") && second.contains("a=d,d=I,q=2,i=1"), "{second:?}");

        // Something is in the way of the next file.
        let in_the_way = pixels.sent[0].with_file_name(format!(
            "tty-graphics-protocol-cyclorama-{}-{}",
            std::process::id(),
            pixels.count + 1
        ));
        fs::write(&in_the_way, "").unwrap();
        assert!(send(&mut pixels, 3).is_err());
        let next = send(&mut pixels, 4).unwrap();
        assert!(next.contains(",i=1;") && next.contains("a=d,d=I,q=2,i=2"), "{next:?}");
        pixels.clean_up();
        assert!(!in_the_way.exists());
    }

    #[test]
    fn answers_are_understood() {
        let yes = b"\x1b_Gi=1;OK\x1b\\\x1b[?62;22;52c";
        assert!(is_complete(yes) && is_yes(yes));
        assert!(!is_complete(&yes[..yes.len() - 1]));
        assert!(!is_complete(b"\x1b_Gi=1;ENOENT: can't open\x1b\\"));
        let no = b"\x1b_Gi=1;EBADF:no such file\x1b\\\x1b[?62c";
        assert!(is_complete(no) && !is_yes(no));
        assert!(!is_yes(b"\x1b[?6c"));
    }
}
