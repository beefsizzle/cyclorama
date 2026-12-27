//! Lets a second `cyclorama run` hand its picture to the one that is already running.

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::scene::Overrides;
use crate::state::Wallpaper;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Show another wallpaper, with the command line overrides it was started with.
    Show(Wallpaper, Overrides),
    /// Load the picture and its config again.
    Reload,
    /// Which wallpaper is showing?
    Status,
    Stop,
}

/// What came of a request.
#[derive(Debug, PartialEq)]
pub enum Answer {
    NotRunning,
    /// Done, with the wallpaper that is showing now.
    Done(Option<Wallpaper>),
}

type Reply = std::result::Result<Option<Wallpaper>, String>;

/// One socket per compositor. `None` without `XDG_RUNTIME_DIR`.
pub fn socket_path() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    let display = env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    // WAYLAND_DISPLAY may also be a full path.
    let name = Path::new(&display).file_name()?.to_string_lossy();
    Some(dir.join(format!("cyclorama-{name}.sock")))
}

/// Sends `request` to the running wallpaper, if there is one.
pub fn send(socket: &Path, request: &Request) -> Result<Answer> {
    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(e) if nobody_listens(&e) => return Ok(Answer::NotRunning),
        Err(e) => return Err(e.into()),
    };
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write_line(&mut stream, request)?;
    let reply: Reply = read_line(&stream)
        .map_err(|e| Error::Usage(format!("the running wallpaper didn't answer: {e}")))?;
    reply.map(Answer::Done).map_err(Error::Usage)
}

fn nobody_listens(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

/// The running wallpaper's end of the socket. The file goes away with it.
pub struct Listener {
    path: PathBuf,
}

impl Listener {
    pub fn bind(path: &Path) -> Result<(Self, UnixListener)> {
        match UnixStream::connect(path) {
            Ok(_) => return Err(Error::Usage("a wallpaper is already running".into())),
            // Left behind by one that was killed.
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => fs::remove_file(path)?,
            Err(_) => {}
        }
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        Ok((Self { path: path.into() }, listener))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Reads one request and answers it with the outcome of `handle`.
pub fn answer(
    mut stream: UnixStream,
    handle: impl FnOnce(Request) -> Result<Option<Wallpaper>>,
) -> Result<()> {
    // The wallpaper stands still meanwhile, so a silent client can't hold it up for long.
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let reply: Reply = read_line(&stream)
        .and_then(handle)
        .map_err(|e| e.to_string());
    write_line(&mut stream, &reply)
}

fn write_line(stream: &mut UnixStream, message: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    Ok(())
}

fn read_line<T: for<'de> Deserialize<'de>>(stream: &UnixStream) -> Result<T> {
    let mut line = String::new();
    BufReader::new(stream.take(64 * 1024)).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ScaleMode;

    #[test]
    fn requests_reach_the_running_wallpaper() {
        let dir = env::temp_dir().join("cyclorama_test_control");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.sock");
        let overrides = Overrides {
            scale: Some(ScaleMode::Contain),
            fps: Some(7),
            ..Overrides::default()
        };
        let wallpaper = Wallpaper::new(Path::new("/walls/lake.png"), None).unwrap();
        let request = Request::Show(wallpaper.clone(), overrides);
        assert_eq!(send(&path, &request).unwrap(), Answer::NotRunning);

        // A socket file that nobody listens on anymore.
        drop(UnixListener::bind(&path).unwrap());
        assert_eq!(send(&path, &request).unwrap(), Answer::NotRunning);

        let (guard, listener) = Listener::bind(&path).unwrap();
        assert!(Listener::bind(&path).is_err());
        // The attempt above also connected.
        drop(listener.accept().unwrap());
        listener.set_nonblocking(false).unwrap();

        let expected = request.clone();
        let server = std::thread::spawn(move || {
            answer(listener.accept().unwrap().0, |r| {
                assert_eq!(r, expected);
                let Request::Show(wallpaper, _) = r else {
                    unreachable!()
                };
                Ok(Some(wallpaper))
            })
            .unwrap();
            answer(listener.accept().unwrap().0, |_| {
                Err(Error::Usage("no such picture".into()))
            })
            .unwrap();
        });
        assert_eq!(
            send(&path, &request).unwrap(),
            Answer::Done(Some(wallpaper))
        );
        assert_eq!(
            send(&path, &request).unwrap_err().to_string(),
            "no such picture"
        );
        server.join().unwrap();

        drop(guard);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
