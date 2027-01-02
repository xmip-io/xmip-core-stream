#![forbid(unsafe_code)]

//! The Xmip Stream: what arrived or what a step wrote, byte for byte, and
//! immutable.
//!
//! **Immutable, because it is all about evidence** (the owner, 2026-12-31).
//! A [`XmipStream`] is made whole, by [`XmipStream::of`], with everything it
//! says: its identity, the one it was made from and the [`BaseStream`] it
//! encapsulates. There is no way to set, add or remove anything afterwards,
//! and none may be added here (`runtime-model.md` section 3).
//!
//! **What it is made of is shared, never copied.** A [`BaseStream`] is the
//! bytes, held in memory or **kept** where they were written — the Ledger's
//! chunks — and what is known of them. It has no identity. An incoming stream
//! is one while the gates read it, and a next Xmip Stream over the same bytes
//! encapsulates the same one, in memory and in Xmip Storage (the owner,
//! 2026-12-31: *`XmipStreams` can be inherited, related for speed and storage.
//! But their integrity still stands*).
//!
//! A kept stream is read a piece at a time through [`BaseStream::reader`], or
//! whole, once, by the first [`BaseStream::load`] that reads it — what a gate
//! that reads the whole content asks for, and nothing else does. A read that
//! fails says so, as [`Unread`]; it is never taken for content. It may be read
//! whole only up to a most ([`BaseStream::whole_within`]): kept content longer
//! than that is refused, never read whole — the ceiling a step that must hold
//! a Message whole takes it to (`runtime-model.md` section 3).
//!
//! **It says what encoding its text is in** ([`BaseStream::encoding`]),
//! where something said it as it arrived or Xmip wrote it; one that says
//! nothing is binary, or text nothing named. Its bytes are never changed
//! for that (ADR-0038, amendment 2026-12-29): what reads text asks for it
//! in UTF-8 ([`BaseStream::utf8`]), which is itself where it is UTF-8 already
//! and otherwise is translated once, by the first that asks, and shared by
//! every clone. One nothing reads is translated by nothing.
//!
//! **It is parsed once by all that read it together** ([`BaseStream::form`]):
//! a JSON value or an XML document is kept of it while something holds its
//! forms ([`BaseStream::keep_forms`]), and never longer.
mod base;
mod error;
mod form;
mod reading;
mod text;

pub use base::{BaseStream, Content};
pub use error::{NotEncoded, TextError, Unread};
pub use form::KeptForms;

use std::ops::Deref;
use std::sync::Arc;
use xcore::{SharedBytes, Word, XmipStreamId};

/// The Xmip Stream: one identity, one content, for good.
///
/// It encapsulates a [`BaseStream`] and reads as one. Nothing in it is
/// settable: a different one is a new one, made by an Assignment or a
/// Transformation, that names this one as its predecessor. This one never
/// knows of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmipStream {
    id: XmipStreamId,
    previous: Option<XmipStreamId>,
    base: BaseStream,
}

impl XmipStream {
    /// The Xmip Stream `id` of `base`, made from the one `previous` names, or
    /// from none where it arrived.
    #[must_use]
    pub const fn of(id: XmipStreamId, previous: Option<XmipStreamId>, base: BaseStream) -> Self {
        Self { id, previous, base }
    }

    /// One made from none, whose content is `bytes`, in memory.
    #[must_use]
    pub fn new(id: XmipStreamId, bytes: impl Into<SharedBytes>, media_type: Option<Word>) -> Self {
        Self::of(id, None, BaseStream::new(bytes, media_type))
    }

    /// One made from none, of `length` bytes kept where `content` reads them.
    #[must_use]
    pub fn kept(
        id: XmipStreamId,
        length: u64,
        media_type: Option<Word>,
        content: Arc<dyn Content>,
    ) -> Self {
        Self::of(id, None, BaseStream::kept(length, media_type, content))
    }

    #[must_use]
    pub const fn id(&self) -> XmipStreamId {
        self.id
    }

    /// The Xmip Stream this one was made from, where it did not arrive.
    #[must_use]
    pub const fn previous_stream_id(&self) -> Option<XmipStreamId> {
        self.previous
    }

    /// What it encapsulates, for the next Xmip Stream over the same bytes: a
    /// clone of it shares them.
    #[must_use]
    pub const fn base(&self) -> &BaseStream {
        &self.base
    }
}

/// It reads as what it encapsulates. There is no `DerefMut`, and none may be
/// added: it would open what is immutable.
impl Deref for XmipStream {
    type Target = BaseStream;

    fn deref(&self) -> &BaseStream {
        &self.base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use context::Context;
    use xcore::ScalarValue;

    fn arrived() -> XmipStream {
        let context = Context::new().with_value("file.folder", ScalarValue::Text("/in".into()));
        let base = BaseStream::new(b"<a/>".to_vec(), None).with_context(context);
        XmipStream::of(XmipStreamId::new(1), None, base)
    }

    #[test]
    fn a_next_one_names_its_predecessor_and_shares_its_bytes() {
        let first = arrived();
        let base = first.base().clone().with_context(Context::new());
        let next = XmipStream::of(XmipStreamId::new(2), Some(first.id()), base);

        assert_eq!(next.previous_stream_id(), Some(first.id()));
        let (one, two) = (first.load().expect("held"), next.load().expect("held"));
        assert!(std::ptr::eq(one, two), "shared, never copied");
    }

    #[test]
    fn what_is_made_from_it_changes_nothing_in_it() {
        let first = arrived();
        let taken = first.base().clone().with_context(Context::new());
        assert!(taken.context().is_empty());
        assert_eq!(first, arrived());
        assert_eq!(first.previous_stream_id(), None);
    }
}
