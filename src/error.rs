use std::fmt;
use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// A file the user named couldn't be read.
    File(PathBuf, io::Error),
    Write(PathBuf, io::Error),
    PngDecode(png::DecodingError),
    PngEncode(png::EncodingError),
    TomlDe(toml::de::Error),
    TomlSer(toml::ser::Error),
    Json(serde_json::Error),
    InvalidScene(String),
    /// The command was asked to do something it shouldn't, such as overwrite its input.
    Usage(String),
    #[cfg(feature = "bake")]
    Image(image::ImageError),
    #[cfg(feature = "wayland")]
    Wayland(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::File(path, e) => write!(f, "can't open {}: {e}", path.display()),
            Error::Write(path, e) => write!(f, "can't save {}: {e}", path.display()),
            Error::PngDecode(e) => write!(f, "PNG decode error: {e}"),
            Error::PngEncode(e) => write!(f, "PNG encode error: {e}"),
            Error::TomlDe(e) => write!(f, "{e}"),
            Error::TomlSer(e) => write!(f, "TOML serialize error: {e}"),
            Error::Json(e) => write!(f, "JSON parse error: {e}"),
            Error::InvalidScene(msg) => write!(f, "invalid scene: {msg}"),
            Error::Usage(msg) => write!(f, "{msg}"),
            #[cfg(feature = "bake")]
            Error::Image(e) => write!(f, "image error: {e}"),
            #[cfg(feature = "wayland")]
            Error::Wayland(msg) => write!(f, "Wayland error: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) | Error::File(_, e) | Error::Write(_, e) => Some(e),
            Error::PngDecode(e) => Some(e),
            Error::PngEncode(e) => Some(e),
            Error::TomlDe(e) => Some(e),
            Error::TomlSer(e) => Some(e),
            Error::Json(e) => Some(e),
            Error::InvalidScene(_) | Error::Usage(_) => None,
            #[cfg(feature = "bake")]
            Error::Image(e) => Some(e),
            #[cfg(feature = "wayland")]
            Error::Wayland(_) => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<png::DecodingError> for Error {
    fn from(e: png::DecodingError) -> Self {
        Error::PngDecode(e)
    }
}

impl From<png::EncodingError> for Error {
    fn from(e: png::EncodingError) -> Self {
        Error::PngEncode(e)
    }
}

impl From<toml::de::Error> for Error {
    fn from(e: toml::de::Error) -> Self {
        Error::TomlDe(e)
    }
}

impl From<toml::ser::Error> for Error {
    fn from(e: toml::ser::Error) -> Self {
        Error::TomlSer(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

#[cfg(feature = "bake")]
impl From<image::ImageError> for Error {
    fn from(e: image::ImageError) -> Self {
        Error::Image(e)
    }
}
