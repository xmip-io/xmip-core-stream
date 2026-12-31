//! Preserve the cause of an input failure across units that report only
//! whether the content was acceptable. The common path locks no mutex
//! while reading a chunk.

use std::io::{self, Read};

use crate::Unread;
use crate::base::Kept;

struct Reading<'a> {
    source: &'a Kept,
    inner: Box<dyn Read + Send + 'a>,
    remaining: u64,
}

pub(super) fn open(source: &Kept) -> io::Result<Box<dyn Read + Send + '_>> {
    let inner = source
        .content
        .reader()
        .inspect_err(|why| record(source, why))?;
    Ok(Box::new(Reading {
        source,
        inner,
        remaining: source.length,
    }))
}

fn record(source: &Kept, why: &io::Error) {
    if why.kind() != io::ErrorKind::Interrupted {
        *source.failed() = Some(Unread::new(why.kind(), why.to_string()));
    }
}

impl Read for Reading<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let count = self
            .inner
            .read(bytes)
            .inspect_err(|why| record(self.source, why))?;
        if count == 0 && self.remaining == 0 {
            *self.source.failed() = None;
            return Ok(0);
        }
        let read = u64::try_from(count).unwrap_or(u64::MAX);
        if count == 0 || read > self.remaining {
            let kind = if count == 0 {
                io::ErrorKind::UnexpectedEof
            } else {
                io::ErrorKind::InvalidData
            };
            let why = io::Error::new(kind, "the Stream length differs from the kept length");
            record(self.source, &why);
            return Err(why);
        }
        self.remaining -= read;
        Ok(count)
    }
}
