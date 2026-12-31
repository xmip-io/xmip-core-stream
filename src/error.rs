//! Why a Stream's content could not be had: not read, or read and not text.

use std::fmt;
use std::io;
use std::str::Utf8Error;

/// Why kept content could not be read whole: the kind of the failure, as
/// [`io::ErrorKind`] names it, and what was met. Content that is not as long
/// as kept is [`io::ErrorKind::UnexpectedEof`] where it is shorter and
/// [`io::ErrorKind::InvalidData`] where it is longer; content longer than
/// the most its Stream is read whole to was not read at all
/// ([`Unread::too_large`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    kind: io::ErrorKind,
    message: String,
    above: bool,
}

impl Unread {
    #[must_use]
    pub fn new(kind: io::ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            above: false,
        }
    }

    /// Content of `length` bytes not read whole, being above the `most` its
    /// Stream is read whole to (`XmipStream::whole_within`): of the kind
    /// [`io::ErrorKind::FileTooLarge`], and nothing of it was read.
    #[must_use]
    pub fn too_large(length: u64, most: u64) -> Self {
        Self {
            above: true,
            ..Self::new(
                io::ErrorKind::FileTooLarge,
                format!("the Stream is {length} bytes, above the {most} it is read whole to"),
            )
        }
    }

    /// Whether it was not read whole for being above the most its Stream is
    /// read whole to ([`Unread::too_large`]), rather than for a read that
    /// failed.
    #[must_use]
    pub const fn is_too_large(&self) -> bool {
        self.above
    }

    /// The kind of the failure, as the read that met it named it.
    #[must_use]
    pub const fn kind(&self) -> io::ErrorKind {
        self.kind
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Unread {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Unread {}

/// An I/O error of the same kind, for a caller that answers in I/O.
impl From<Unread> for io::Error {
    fn from(unread: Unread) -> Self {
        Self::new(unread.kind, unread.message)
    }
}

/// Why bytes are not text in the encoding their Stream says, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotEncoded(pub(crate) String);

impl fmt::Display for NotEncoded {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for NotEncoded {}

/// Why a Stream's content is not text: it could not be read, or it was read
/// and is not UTF-8, or not the encoding it says. A read that failed is
/// never one of the others: it says nothing of what the content is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextError {
    /// The content could not be read whole.
    Unread(Unread),
    /// The content was read and is not UTF-8; the error says where it stops
    /// being it.
    NotUtf8(Utf8Error),
    /// The content was read and is not the encoding its Stream says.
    NotEncoded(NotEncoded),
}

impl fmt::Display for TextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unread(unread) => unread.fmt(formatter),
            Self::NotUtf8(refused) => write!(formatter, "the Stream is not UTF-8: {refused}"),
            Self::NotEncoded(refused) => refused.fmt(formatter),
        }
    }
}

impl std::error::Error for TextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unread(unread) => Some(unread),
            Self::NotUtf8(refused) => Some(refused),
            Self::NotEncoded(refused) => Some(refused),
        }
    }
}

impl From<NotEncoded> for TextError {
    fn from(refused: NotEncoded) -> Self {
        Self::NotEncoded(refused)
    }
}

impl From<Unread> for TextError {
    fn from(unread: Unread) -> Self {
        Self::Unread(unread)
    }
}

/// An I/O error: a read failure of its own kind, text that is not UTF-8
/// [`io::ErrorKind::InvalidData`].
impl From<TextError> for io::Error {
    fn from(refused: TextError) -> Self {
        match refused {
            TextError::Unread(unread) => unread.into(),
            TextError::NotUtf8(refused) => Self::new(io::ErrorKind::InvalidData, refused),
            TextError::NotEncoded(refused) => Self::new(io::ErrorKind::InvalidData, refused),
        }
    }
}
