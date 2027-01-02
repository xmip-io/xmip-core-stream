//! What a Stream's content is parsed into, a JSON value or an XML document,
//! kept while something holds it and by nothing afterwards: the steps over
//! one Stream parse it once between them, and a parsed document, many times
//! the size of its bytes, is not held for as long as the Stream is.

use std::any::{Any, TypeId};
use std::fmt;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use xcore::lock::Locked;

use crate::BaseStream;

type Found = Arc<dyn Any + Send + Sync>;

/// The forms kept of one Stream, each under its own type.
#[derive(Default)]
pub(super) struct Forms(Mutex<Vec<(TypeId, Found)>>);

/// Why a Stream is not a `T`, as the parse that refused it said.
struct Refusal<T, E>(Arc<E>, PhantomData<fn() -> T>);

impl Forms {
    fn find<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let found = self
            .0
            .locked()
            .iter()
            .find(|(kind, _)| *kind == TypeId::of::<T>())
            .map(|(_, found)| Arc::clone(found));
        found?.downcast().ok()
    }

    fn take<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let mut kept = self.0.locked();
        let at = kept
            .iter()
            .position(|(kind, _)| *kind == TypeId::of::<T>())?;
        kept.swap_remove(at).1.downcast().ok()
    }

    fn keep<T: Any + Send + Sync>(&self, form: Arc<T>) {
        let mut kept = self.0.locked();
        if kept.iter().all(|(kind, _)| *kind != TypeId::of::<T>()) {
            kept.push((TypeId::of::<T>(), form));
        }
    }
}

/// The forms of one Stream are kept for as long as this is held.
#[must_use = "the forms are kept only while this is held"]
pub struct KeptForms(Arc<Forms>);

impl fmt::Debug for KeptForms {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("KeptForms")
            .field(&self.0.0.locked().len())
            .finish()
    }
}

impl BaseStream {
    /// Keep what this Stream, or a clone of it, is parsed into from now on,
    /// until the last one holding it lets go.
    pub fn keep_forms(&self) -> KeptForms {
        let mut kept = self.text.forms.locked();
        KeptForms(kept.upgrade().unwrap_or_else(|| {
            let forms = Arc::default();
            *kept = Arc::downgrade(&forms);
            forms
        }))
    }

    /// This Stream as a `T`: the one kept, else what `parse` makes of it,
    /// which is kept where the forms are ([`BaseStream::keep_forms`]). A
    /// refusal is kept too; a Stream that could not be read is none, and is
    /// read again.
    ///
    /// # Errors
    /// As `parse`.
    pub fn form<T, E>(&self, parse: impl FnOnce(&Self) -> Result<T, E>) -> Result<Arc<T>, Arc<E>>
    where
        T: Any + Send + Sync,
        E: Any + Send + Sync,
    {
        let forms = self.text.forms.locked().upgrade();
        if let Some(forms) = &forms {
            if let Some(form) = forms.find::<T>() {
                return Ok(form);
            }
            if let Some(refusal) = forms.find::<Refusal<T, E>>() {
                return Err(Arc::clone(&refusal.0));
            }
        }
        let parsed = parse(self).map(Arc::new).map_err(Arc::new);
        if let Some(forms) = forms {
            match &parsed {
                Ok(form) => forms.keep(Arc::clone(form)),
                Err(refused) if self.unread().is_none() => {
                    forms.keep(Arc::new(Refusal::<T, E>(Arc::clone(refused), PhantomData)));
                }
                Err(_) => {}
            }
        }
        parsed
    }

    /// This Stream is `form`, which something holding it to more than being a
    /// `T` has parsed: kept for those that ask no more, where the forms are.
    #[must_use]
    pub fn is_form<T: Any + Send + Sync>(&self, form: T) -> Arc<T> {
        let form = Arc::new(form);
        let forms = self.text.forms.locked().upgrade();
        if let Some(forms) = forms {
            forms.keep(Arc::clone(&form));
        }
        form
    }

    /// The `T` kept of this Stream, no longer kept: for what makes a next
    /// Stream of it and changes the form to do so.
    #[must_use]
    pub fn take_form<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.text.forms.locked().upgrade()?.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn length(parsed: &Cell<u32>) -> impl Fn(&BaseStream) -> Result<usize, String> {
        move |stream| {
            parsed.set(parsed.get() + 1);
            match stream.len() {
                0 => Err("empty".to_string()),
                length => Ok(length),
            }
        }
    }

    #[test]
    fn a_form_is_parsed_once_while_it_is_kept_and_let_go_after() {
        let parsed = Cell::new(0);
        let stream = BaseStream::new(b"abc".to_vec(), None);
        let read = |stream: &BaseStream| *stream.form(length(&parsed)).expect("a length");
        let kept = stream.keep_forms();
        let clone = stream.clone();
        let again = clone.keep_forms();
        assert_eq!((read(&stream), read(&clone)), (3, 3));
        drop(kept);
        assert_eq!((read(&stream), parsed.get()), (3, 1), "the other holds it");
        drop(again);
        read(&stream);
        read(&stream);
        assert_eq!(parsed.get(), 3, "nothing holds it");
    }

    #[test]
    fn a_refusal_is_kept_as_it_was_said() {
        let parsed = Cell::new(0);
        let empty = BaseStream::new(Vec::new(), None);
        let _kept = empty.keep_forms();
        for _ in 0..3 {
            let refused = empty.form(length(&parsed)).expect_err("empty");
            assert_eq!(*refused, "empty");
        }
        assert_eq!(parsed.get(), 1);
    }

    #[test]
    fn a_form_handed_in_is_the_one_read_and_one_taken_is_kept_no_more() {
        let parsed = Cell::new(0);
        let stream = BaseStream::new(b"abc".to_vec(), None);
        assert_eq!(*stream.is_form(7_usize), 7);
        assert_eq!(stream.take_form::<usize>(), None, "nothing holds it");
        let _kept = stream.keep_forms();
        let _form = stream.is_form(7_usize);
        assert_eq!(stream.form(length(&parsed)).as_deref(), Ok(&7));
        assert_eq!(stream.take_form::<usize>().as_deref(), Some(&7));
        assert_eq!(stream.form(length(&parsed)).as_deref(), Ok(&3));
        assert_eq!(parsed.get(), 1);
    }
}
