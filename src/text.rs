//! A Stream read as text: the encoding it says it is in, and its content
//! in UTF-8 or another encoding, translated only where something asks.

use std::io::{self, Read};
use std::str::Utf8Error;
use std::sync::{Mutex, OnceLock, Weak};

use codec::encoding::{Encoding, Translated, Translator};

use crate::form::Forms;
use crate::{BaseStream, NotEncoded, TextError};

/// The bytes read as text, decided by the first that reads them and shared
/// by every clone, so a contract's `identify` and `validate` and a path's
/// read decode the Stream once between them. A read that failed decides
/// nothing and is not kept here.
#[derive(Default)]
pub(super) struct Text {
    read: OnceLock<Result<Box<str>, Utf8Error>>,
    /// The Stream in UTF-8, where it is in another encoding.
    utf8: OnceLock<Result<BaseStream, NotEncoded>>,
    /// What it is parsed into, while something holds it.
    pub(super) forms: Mutex<Weak<Forms>>,
}

impl BaseStream {
    /// The same Stream, its text in `encoding`, which nothing checks here:
    /// what reads the text does. A media type that names a `charset` names
    /// this one, so the two never say different things.
    #[must_use]
    pub fn written_in(mut self, encoding: Option<Encoding>) -> Self {
        if let (Some(encoding), Some(media)) = (encoding, &self.media_type)
            && let Some(renamed) = codec::mime::with_charset(media, encoding.name())
        {
            self.media_type = Some(renamed.into());
        }
        self.encoding = encoding;
        self
    }

    /// The encoding its text is in; nothing where nothing said one, which is
    /// how a Stream that is no text says so.
    #[must_use]
    pub const fn encoding(&self) -> Option<Encoding> {
        self.encoding
    }

    /// The Stream as a reader of text takes it: itself where it is in UTF-8
    /// or says no encoding, else its translation into UTF-8, made whole by
    /// the first call and shared by every clone, its XML declaration naming
    /// UTF-8 and its byte order mark set aside.
    ///
    /// # Errors
    /// [`TextError::Unread`] as [`BaseStream::load`] says it, and nothing is
    /// kept, so a later call reads again; [`TextError::NotEncoded`] where
    /// the bytes are not the encoding it says, which is kept.
    pub fn utf8(&self) -> Result<&Self, TextError> {
        let Some(from) = self.encoding.filter(|from| *from != Encoding::UTF_8) else {
            return Ok(self);
        };
        let translated = if let Some(translated) = self.text.utf8.get() {
            translated
        } else {
            let bytes = self.load()?;
            self.text.utf8.get_or_init(|| {
                codec::encoding::translated(bytes, from, Encoding::UTF_8)
                    .map(|text| {
                        let mut utf8 = Self::new(text, self.media_type.clone())
                            .written_in(Some(Encoding::UTF_8));
                        utf8.context.clone_from(&self.context);
                        utf8
                    })
                    .map_err(|refused| NotEncoded(refused.message))
            })
        };
        translated
            .as_ref()
            .map_err(|refused| refused.clone().into())
    }

    /// The content from its start as [`BaseStream::utf8`] has it, translated a
    /// piece at a time as it is read and never held whole.
    ///
    /// # Errors
    /// Where kept content cannot be reached. Bytes that are not the
    /// encoding are refused as they are read,
    /// [`io::ErrorKind::InvalidData`].
    pub fn utf8_reader(&self) -> io::Result<Box<dyn Read + Send + '_>> {
        self.reader_in(Encoding::UTF_8)
    }

    /// The content from its start written in `to`: as it is where that is
    /// what it is in, else translated a piece at a time as it is read. A
    /// Stream that says no encoding is read as UTF-8.
    ///
    /// # Errors
    /// As [`BaseStream::utf8_reader`], and a character `to` cannot write.
    pub fn reader_in(&self, to: Encoding) -> io::Result<Box<dyn Read + Send + '_>> {
        let reader = self.reader()?;
        let from = self.encoding.unwrap_or(Encoding::UTF_8);
        if from == to {
            return Ok(reader);
        }
        let mut translator = Translator::new(from, to);
        if self.media_type().is_some_and(codec::mime::is_xml) {
            translator = translator.declaring();
        }
        Ok(Box::new(Translated::new(reader, translator)))
    }

    /// The text, whatever encoding it is in. It is decoded on the first call that
    /// reads them and the answer is kept, so every later call, on this
    /// Stream or a clone of it, costs nothing.
    ///
    /// # Errors
    /// [`TextError::Unread`] where the content could not be read, as
    /// [`BaseStream::load`] says, and nothing is kept, so a later call reads
    /// again; [`TextError::NotUtf8`] where it was read and is not UTF-8, or
    /// [`TextError::NotEncoded`] not the encoding it says, which are kept.
    pub fn text(&self) -> Result<&str, TextError> {
        let stream = self.utf8()?;
        let decoded = if let Some(decoded) = stream.text.read.get() {
            decoded
        } else {
            let bytes = stream.load()?;
            stream
                .text
                .read
                .get_or_init(|| str::from_utf8(bytes).map(Box::from))
        };
        decoded
            .as_deref()
            .map_err(|refused| TextError::NotUtf8(*refused))
    }
}
