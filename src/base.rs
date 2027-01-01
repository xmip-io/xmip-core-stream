use codec::encoding::Encoding;
use context::Context;
use std::fmt;
use std::io::{self, Read};
use std::sync::{Arc, Mutex, OnceLock};
use xcore::lock::Locked;
use xcore::{SharedBytes, Word};

use crate::Unread;
use crate::reading;
use crate::text::Text;

/// Where a kept Stream's content is read from: the Ledger's chunks, for one.
pub trait Content: Send + Sync {
    /// The content from its start, read in pieces as the reader asks, so no
    /// more of it is in memory than the reader holds.
    ///
    /// # Errors
    /// Where the content cannot be reached.
    fn reader(&self) -> io::Result<Box<dyn Read + Send + '_>>;
}

/// The context properties of a Stream that has none.
static NONE: Context = Context::new();

/// The bytes, held or kept, with what is known of them: their media type, the
/// encoding of their text and the context properties of the incoming stream.
///
/// **It is no Xmip Stream.** It has no identity, so it may be given what is
/// learned of it while the gates read it. A [`crate::XmipStream`] encapsulates
/// it once all of it is known, and from then on nothing is set.
///
/// A clone shares the content, the context properties and the text read from
/// the content, in memory and where it is kept.
#[derive(Clone)]
pub struct BaseStream {
    pub(super) media_type: Option<Word>,
    body: Body,
    pub(super) encoding: Option<Encoding>,
    /// None where it has no more than its media type and its encoding.
    pub(super) context: Option<Arc<Context>>,
    pub(super) text: Arc<Text>,
    /// The most kept content is read whole to: past it, [`BaseStream::load`]
    /// refuses and reads nothing.
    most: u64,
}

#[derive(Clone)]
enum Body {
    Held(SharedBytes),
    Kept(Arc<Kept>),
}

pub(super) struct Kept {
    pub(super) length: u64,
    pub(super) content: Arc<dyn Content>,
    /// The content read whole, by the first [`BaseStream::load`] that read it.
    loaded: OnceLock<SharedBytes>,
    /// Why the last whole read failed, where none has succeeded since; held
    /// while the content is read whole, so it is read once at a time.
    failed: Mutex<Option<Unread>>,
}

impl BaseStream {
    /// A Stream whose content is `bytes`, in memory: a `Vec` taken over as
    /// it is, never copied.
    #[must_use]
    pub fn new(bytes: impl Into<SharedBytes>, media_type: Option<Word>) -> Self {
        Self {
            media_type,
            body: Body::Held(bytes.into()),
            encoding: None,
            context: None,
            text: Arc::default(),
            most: u64::MAX,
        }
    }

    /// A Stream of `length` bytes kept where `content` reads it from.
    #[must_use]
    pub fn kept(length: u64, media_type: Option<Word>, content: Arc<dyn Content>) -> Self {
        Self {
            media_type,
            body: Body::Kept(Arc::new(Kept {
                length,
                content,
                loaded: OnceLock::new(),
                failed: Mutex::new(None),
            })),
            encoding: None,
            context: None,
            text: Arc::default(),
            most: u64::MAX,
        }
    }

    /// The same Stream, its kept content read whole only up to `most` bytes:
    /// longer, [`BaseStream::load`] refuses it and reads nothing, saying so as
    /// [`Unread::too_large`], while [`BaseStream::reader`] reads it in pieces
    /// still. What a step that must hold a Message whole takes it to; content
    /// held in memory is whole already, and is not held to it.
    #[must_use]
    pub fn whole_within(mut self, most: u64) -> Self {
        self.most = most;
        self
    }

    #[must_use]
    pub fn media_type(&self) -> Option<&str> {
        self.media_type.as_deref()
    }

    /// The same Stream with the context properties `context`: what the
    /// incoming stream had, given as the Stream is made of it.
    #[must_use]
    pub fn with_context(mut self, context: Context) -> Self {
        self.context = (!context.is_empty()).then(|| Arc::new(context));
        self
    }

    /// The same Stream with the context properties of `from`, which it is made
    /// of: shared, never copied.
    #[must_use]
    pub fn with_context_of(mut self, from: &Self) -> Self {
        self.context.clone_from(&from.context);
        self
    }

    /// Its context properties, beside its media type and its encoding.
    #[must_use]
    pub fn context(&self) -> &Context {
        self.context.as_deref().unwrap_or(&NONE)
    }

    /// The same Stream, its content of the media type `media`.
    #[must_use]
    pub fn of_type(mut self, media: Option<Word>) -> Self {
        self.media_type = media;
        self
    }

    /// The media type as what is made of this Stream carries it on: the same
    /// text, never a copy.
    #[must_use]
    pub fn shared_media_type(&self) -> Option<Word> {
        self.media_type.clone()
    }

    /// Its length in bytes, read from nothing.
    #[must_use]
    pub fn length(&self) -> u64 {
        match &self.body {
            Body::Held(bytes) => bytes.len() as u64,
            Body::Kept(kept) => kept.length,
        }
    }

    /// Its length in bytes, as this machine counts them.
    #[must_use]
    pub fn len(&self) -> usize {
        usize::try_from(self.length()).unwrap_or(usize::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.length() == 0
    }

    /// The content from its start, a piece at a time: held bytes as they
    /// are, kept content as [`Content::reader`] reads it — never whole.
    ///
    /// # Errors
    /// Where kept content cannot be reached.
    pub fn reader(&self) -> io::Result<Box<dyn Read + Send + '_>> {
        match &self.body {
            Body::Held(bytes) => Ok(Box::new(&bytes[..])),
            Body::Kept(kept) => match kept.loaded.get() {
                Some(bytes) => Ok(Box::new(&bytes[..])),
                None => reading::open(kept),
            },
        }
    }

    /// The content whole, in memory: held bytes as they are, kept content
    /// read once, by the first call that reads it, and shared by every
    /// clone. The one way to the whole content: a gate that reads in pieces
    /// asks [`BaseStream::reader`].
    ///
    /// # Errors
    /// Where kept content could not be read, or was not as long as kept. A
    /// failure is not kept as the answer: the next call reads again, since
    /// what failed once may be read the next time. Kept content longer than
    /// the most it is read whole to ([`BaseStream::whole_within`]) is refused
    /// without a read, every time.
    pub fn load(&self) -> Result<&[u8], Unread> {
        self.whole().map(|bytes| &**bytes)
    }

    /// The content whole, as [`BaseStream::load`] gives it, shared and not
    /// copied: for what keeps it longer than it has this Stream.
    ///
    /// # Errors
    /// As [`BaseStream::load`].
    pub fn shared(&self) -> Result<SharedBytes, Unread> {
        self.whole().cloned()
    }

    /// The content where it is in memory whole already, and nothing where it
    /// would have to be read.
    #[must_use]
    pub fn in_memory(&self) -> Option<&SharedBytes> {
        match &self.body {
            Body::Held(bytes) => Some(bytes),
            Body::Kept(kept) => kept.loaded.get(),
        }
    }

    fn whole(&self) -> Result<&SharedBytes, Unread> {
        match &self.body {
            Body::Held(bytes) => Ok(bytes),
            Body::Kept(kept) if kept.length > self.most => Err(kept.refused(self.most)),
            Body::Kept(kept) => kept.load(),
        }
    }

    /// Why a whole or streaming read of kept content failed, where it failed and
    /// none has succeeded since: what a caller asks after a gate refused, to
    /// tell a Stream that could not be read from content that was refused.
    #[must_use]
    pub fn unread(&self) -> Option<Unread> {
        match &self.body {
            Body::Kept(kept) => kept.failed().clone(),
            Body::Held(_) => None,
        }
    }
}

impl Kept {
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the lock is held across the read, so clones asking at once read the content once"
    )]
    fn load(&self) -> Result<&SharedBytes, Unread> {
        if let Some(bytes) = self.loaded.get() {
            return Ok(bytes);
        }
        // Held while reading, so clones asking at once read the content once.
        let mut failed = self.failed();
        if let Some(bytes) = self.loaded.get() {
            return Ok(bytes);
        }
        match self.read_whole() {
            Ok(bytes) => {
                *failed = None;
                Ok(self.loaded.get_or_init(|| bytes))
            }
            Err(unread) => {
                *failed = Some(unread.clone());
                Err(unread)
            }
        }
    }

    pub(super) fn failed(&self) -> std::sync::MutexGuard<'_, Option<Unread>> {
        self.failed.locked()
    }

    /// Not read whole, being above `most`: kept as why the last whole read
    /// failed, so [`BaseStream::unread`] says so.
    fn refused(&self, most: u64) -> Unread {
        let refused = Unread::too_large(self.length, most);
        *self.failed() = Some(refused.clone());
        refused
    }

    fn read_whole(&self) -> Result<SharedBytes, Unread> {
        let mut bytes = Vec::with_capacity(usize::try_from(self.length).unwrap_or(0));
        self.content
            .reader()
            .and_then(|mut reader| reader.read_to_end(&mut bytes))
            .map_err(|failed| {
                Unread::new(
                    failed.kind(),
                    format!("the Stream could not be read: {failed}"),
                )
            })?;
        let read = bytes.len() as u64;
        if read == self.length {
            return Ok(bytes.into());
        }
        let kind = if read < self.length {
            io::ErrorKind::UnexpectedEof
        } else {
            io::ErrorKind::InvalidData
        };
        Err(Unread::new(
            kind,
            format!("the Stream is {read} bytes, and {} were kept", self.length),
        ))
    }
}

// The text is the bytes read once; it is not part of what a Stream is. Two
// Streams sharing their content are equal without reading it; otherwise both
// are read, and content that cannot be read equals no other.
impl PartialEq for BaseStream {
    fn eq(&self, other: &Self) -> bool {
        self.media_type == other.media_type
            && self.encoding == other.encoding
            && self.context() == other.context()
            && self.length() == other.length()
            && (self.body.shares(&other.body)
                || matches!((self.load(), other.load()), (Ok(one), Ok(two)) if one == two))
    }
}

impl Body {
    fn shares(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Held(one), Self::Held(two)) => one.same(two),
            (Self::Kept(one), Self::Kept(two)) => Arc::ptr_eq(one, two),
            _ => false,
        }
    }
}

impl Eq for BaseStream {}

impl fmt::Debug for BaseStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("BaseStream");
        debug
            .field("media_type", &self.media_type)
            .field("encoding", &self.encoding.map(Encoding::name))
            .field(
                "context",
                &self
                    .context()
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            );
        match &self.body {
            Body::Held(bytes) => debug.field("bytes", bytes),
            Body::Kept(kept) => debug.field("kept", &kept.length),
        };
        debug.finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextError;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use xcore::ScalarValue;

    #[test]
    fn stream_is_immutable_and_shareable() {
        let stream = BaseStream::new(vec![1, 2, 3], Some(codec::mime::OCTET_STREAM.into()));
        let clone = stream.clone();
        assert_eq!(stream.load(), clone.load());
        assert_eq!(stream.len(), 3);
    }

    #[test]
    fn the_bytes_that_came_in_are_the_ones_it_has_and_shares() {
        let bytes = vec![1, 2, 3];
        let at = bytes.as_ptr();
        let stream = BaseStream::new(bytes, None);
        let held = stream.in_memory().expect("in memory");
        assert!(std::ptr::eq(at, held.as_ptr()), "taken over, not copied");
        assert!(held.same(&stream.clone().shared().expect("held")));
    }

    #[test]
    fn it_keeps_its_context_properties_and_so_does_every_clone_and_its_text_in_utf8() {
        let context = Context::new().with_value("file.folder", ScalarValue::Text("/in".into()));
        let stream = latin(b"caf\xe9", None).with_context(context.clone());
        assert_eq!(stream.context(), &context);
        let clone = stream.clone();
        assert_eq!(clone.context(), &context);
        assert_eq!(stream.utf8().expect("text").context(), &context);
        assert_eq!(clone.whole_within(1).context(), &context);
        assert_ne!(stream, latin(b"caf\xe9", None), "part of what it is");
        assert!(latin(b"caf\xe9", None).context().is_empty());
    }

    #[test]
    fn text_is_decoded_once_and_shared_by_every_clone() {
        let stream = BaseStream::new(b"plain".to_vec(), None);
        let clone = stream.clone();
        let first = stream.text().expect("text");
        assert_eq!(first, "plain");
        assert!(std::ptr::eq(first, clone.text().expect("text")));
        assert_eq!(stream, clone);
    }

    #[test]
    fn bytes_that_are_not_utf8_say_where_they_stop() {
        let stream = BaseStream::new(vec![b'a', 0xff], None);
        let Err(TextError::NotUtf8(refused)) = stream.text() else {
            panic!("read, and not text");
        };
        assert_eq!(refused.valid_up_to(), 1);
        assert_eq!(stream.text(), Err(TextError::NotUtf8(refused)), "kept");
    }

    fn latin(bytes: &[u8], media: Option<&str>) -> BaseStream {
        let encoding = Encoding::named("ISO-8859-1").expect("a label");
        BaseStream::new(bytes.to_vec(), media.map(Word::given)).written_in(Some(encoding))
    }

    #[test]
    fn text_in_another_encoding_is_translated_once_and_its_bytes_kept() {
        let stream = latin(b"caf\xe9", Some("text/plain; charset=windows-1252"));
        assert_eq!(
            stream.media_type(),
            Some("text/plain; charset=ISO-8859-1"),
            "never two encodings said"
        );
        let clone = stream.clone();
        let first = stream.utf8().expect("text");
        assert!(std::ptr::eq(first, clone.utf8().expect("text")), "shared");
        assert_eq!(first.encoding(), Some(Encoding::UTF_8));
        assert_eq!(clone.text(), Ok("caf\u{e9}"));
        assert_eq!(stream.load().expect("held"), b"caf\xe9", "as it came");
        let mut pieces = Vec::new();
        let mut reader = stream.utf8_reader().expect("a reader");
        reader.read_to_end(&mut pieces).expect("text");
        assert_eq!(pieces, "caf\u{e9}".as_bytes());
    }

    #[test]
    fn a_stream_in_utf8_or_that_says_no_encoding_is_its_own_text() {
        let plain = BaseStream::new(b"plain".to_vec(), None);
        for stream in [plain.clone(), plain.written_in(Some(Encoding::UTF_8))] {
            assert!(std::ptr::eq(
                &raw const stream,
                stream.utf8().expect("text")
            ));
        }
    }

    #[test]
    fn a_declaration_read_in_utf8_says_utf8() {
        let xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>\xe9</a>";
        let stream = latin(xml, Some(codec::mime::XML));
        let text = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><a>\u{e9}</a>";
        assert_eq!(stream.text(), Ok(text));
        let mut read = String::new();
        let mut reader = stream.utf8_reader().expect("a reader");
        reader.read_to_string(&mut read).expect("text");
        assert_eq!(read, text);
    }

    #[test]
    fn bytes_that_are_not_the_encoding_said_are_refused_and_kept_refused() {
        let odd = BaseStream::new(b"\0a\0".to_vec(), None).written_in(Some(Encoding::UTF_16BE));
        let Err(TextError::NotEncoded(refused)) = odd.text() else {
            panic!("half a character is no text");
        };
        assert_eq!(odd.text(), Err(TextError::NotEncoded(refused)));
    }

    /// Content in memory that counts how often it is read.
    struct Counted(Vec<u8>, AtomicUsize);

    impl Content for Counted {
        fn reader(&self) -> io::Result<Box<dyn Read + Send + '_>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(&self.0[..]))
        }
    }

    #[test]
    fn kept_content_is_read_in_pieces_or_whole_once() {
        let content = Arc::new(Counted(b"<Order/>".to_vec(), AtomicUsize::new(0)));
        let kept = BaseStream::kept(8, None, Arc::<Counted>::clone(&content));
        assert_eq!(kept.len(), 8, "its length reads nothing");
        assert_eq!(content.1.load(Ordering::Relaxed), 0);
        let mut piece = [0u8; 3];
        kept.reader()
            .expect("a reader")
            .read_exact(&mut piece)
            .expect("read");
        assert_eq!(&piece, b"<Or");
        assert_eq!(kept.load().expect("whole"), b"<Order/>");
        assert_eq!(kept.clone().load().expect("shared"), b"<Order/>");
        assert_eq!(content.1.load(Ordering::Relaxed), 2, "whole once, shared");
        assert_eq!(kept, BaseStream::new(b"<Order/>".to_vec(), None));
    }

    #[test]
    fn kept_content_not_as_long_as_kept_says_so() {
        let short = BaseStream::kept(
            9,
            None,
            Arc::new(Counted(b"short".to_vec(), AtomicUsize::new(0))),
        );
        assert!(short.unread().is_none(), "nothing asked for it yet");
        let refused = short.load().expect_err("not as long as kept");
        assert_eq!(refused.kind(), io::ErrorKind::UnexpectedEof);
        assert!(refused.message().contains("5 bytes, and 9"), "{refused}");
        assert_eq!(short.text(), Err(TextError::Unread(refused.clone())));
        assert_eq!(short.unread(), Some(refused));
        assert_eq!(short, short.clone(), "a Stream equals itself unread");
    }

    /// Content whose first read fails, and every later one succeeds.
    struct Flaky(AtomicBool);

    impl Content for Flaky {
        fn reader(&self) -> io::Result<Box<dyn Read + Send + '_>> {
            if self.0.swap(true, Ordering::Relaxed) {
                Ok(Box::new(&b"later"[..]))
            } else {
                Err(io::Error::new(io::ErrorKind::TimedOut, "not yet"))
            }
        }
    }

    #[test]
    fn a_streaming_open_failure_is_visible_to_a_receive_gate() {
        let kept = BaseStream::kept(5, None, Arc::new(Flaky(AtomicBool::new(false))));
        assert!(kept.reader().is_err());
        assert_eq!(
            kept.unread().expect("failed").kind(),
            io::ErrorKind::TimedOut
        );
        let mut bytes = Vec::new();
        kept.reader()
            .expect("retry")
            .read_to_end(&mut bytes)
            .expect("read");
        assert_eq!(bytes, b"later");
        assert_eq!(kept.unread(), None);
    }

    #[test]
    fn a_failed_read_is_said_with_its_kind_and_read_again() {
        let kept = BaseStream::kept(5, None, Arc::new(Flaky(AtomicBool::new(false))));
        let Err(TextError::Unread(unread)) = kept.text() else {
            panic!("the first read fails");
        };
        assert_eq!(unread.kind(), io::ErrorKind::TimedOut);
        assert!(!unread.is_too_large(), "a read that failed, not a refusal");
        assert_eq!(
            io::Error::from(unread.clone()).kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(kept.unread(), Some(unread));
        assert_eq!(
            kept.text(),
            Ok("later"),
            "read again, not kept as the answer"
        );
        assert!(kept.unread().is_none(), "read since");
    }

    #[test]
    fn kept_content_above_the_most_it_is_read_whole_to_is_refused_unread() {
        let content = Arc::new(Counted(b"<Order/>".to_vec(), AtomicUsize::new(0)));
        let above = BaseStream::kept(8, None, Arc::<Counted>::clone(&content));
        let above = above.whole_within(7);
        let refused = above.load().expect_err("one byte above its most");
        assert!(refused.is_too_large(), "{refused}");
        assert_eq!(refused.kind(), io::ErrorKind::FileTooLarge);
        assert!(
            refused.message().contains("8 bytes, above the 7"),
            "{refused}"
        );
        assert_eq!(above.unread(), Some(refused.clone()), "said as unread");
        assert_eq!(above.text(), Err(TextError::Unread(refused)));
        assert_eq!(content.1.load(Ordering::Relaxed), 0, "nothing was read");
        let mut piece = [0u8; 8];
        above
            .reader()
            .expect("a reader")
            .read_exact(&mut piece)
            .expect("read in pieces still");
        assert_eq!(&piece, b"<Order/>");
        let at = BaseStream::kept(8, None, content).whole_within(8);
        assert_eq!(at.load().expect("at its most"), b"<Order/>");
        let held = BaseStream::new(b"held".to_vec(), None).whole_within(1);
        assert_eq!(held.load().expect("in memory already"), b"held");
    }
}
