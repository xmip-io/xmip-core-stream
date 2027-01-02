# xmip-core-stream

The Xmip Stream: what arrived, byte for byte, with the context properties of
the incoming stream it was made of (`BaseStream::context`): the folder and the name
of a file, the database and the row, the headers of a request, and where it
came from. They are given to it as it is made and are never changed, and no
secret is among them (ADR-0003, amendment 2026-12-29). Beside them it is an
identity, an optional media type, the encoding its text is in where it is text
and that is known, and the bytes. The media
type is an `xcore::Word`: what is made of a Stream carries the same text on
(`BaseStream::shared_media_type`) and copies nothing.

A Stream's content is held in memory, as the bytes that came in, taken over and
shared by all that is made of them (`xcore::SharedBytes`), or **kept** where it was written, the
Ledger's chunks: `BaseStream::kept` is a handle — identity, length, media type and
the `Content` its bytes are read from — and nothing holds the whole Stream
until a gate asks for it whole. `BaseStream::reader` reads it a piece at a time;
`BaseStream::load` reads it whole once, shared by every clone, and is the one way
to the whole content. Where kept content cannot be read, or is not as long as
kept, it answers `Unread`, which keeps the `io::ErrorKind` of the failure and
converts into an `io::Error` of that kind; a failure is never empty content,
and it is not kept as the answer: the next call reads again.
`BaseStream::shared` gives the same content to what keeps it longer, and
`BaseStream::in_memory` only where nothing would have to be read for it.
`BaseStream::unread` says why the last whole read failed, where none has
succeeded since, so a caller whose gate refused can tell a Stream that could
not be read from content that was refused. `BaseStream::whole_within` sets the
most kept content is read whole to: longer, `load` refuses it without a
read, `Unread::too_large`, while `reader` reads it in pieces still. It is
the ceiling a step that must hold a Message whole takes it to: arrival sets
it from the node's `[tuning] whole_chunks`, and a Message above it is large,
kept a chunk at a time where its Location takes large Messages and refused
in words where it does not (`doc/architecture/runtime-model.md` section 3;
ADR-0018, amendment 2026-12-03).

`BaseStream::written_in` says the encoding, and corrects the `charset` of a media
type that names another. Nothing is translated for it. `BaseStream::text` reads
the text in UTF-8 once, on the first call that asks, and keeps the answer for
every clone of the Stream: a contract's `identify` and `validate` and a path's
read share one translation. `BaseStream::utf8` answers the same text as a Stream,
itself where it is in UTF-8 already, and `BaseStream::utf8_reader` reads it a piece
at a time and keeps nothing (ADR-0038, amendment 2026-12-29). `TextError` has
three cases that are never one: `Unread`, the content could not be read, which
is not kept; `NotUtf8`, it says no encoding and is not UTF-8; and `NotEncoded`,
it is not in the encoding it says.

`BaseStream::form` answers the content as what it is parsed into, a JSON value or
an XML document, which this module knows nothing of: parsed by the first that asks
and shared by every one after it, for as long as somebody holds
`BaseStream::keep_forms`, and for no longer, since a parsed document is many times
the size of its bytes. `BaseStream::is_form` hands in one that a stricter reader
has parsed, and `BaseStream::take_form` takes it out for a step that changes it
into the next Xmip Stream (ADR-0066, amendment 2027-01-02).

A `XmipStream` is **immutable**: `XmipStream::of` closes a `BaseStream` — the
bytes, their media type, their encoding and their context — under an identity,
and from then on nothing of it changes. A `BaseStream` is made ready before
that, and is reused: one made from another names it
(`XmipStream::previous_stream_id`) and shares its bytes, and the other knows
nothing of it. What arrived is what is kept, and that is what makes replay,
audit and preservation mean anything (the owner, 2026-12-31). A Stream is not a Message
— its Receive Port creates a Message over it once transport security has
admitted its sender, before any Contract judges it (`runtime-model.md`
section 5) — and it belongs to the sender until Xmip accepts it.

`doc/architecture/runtime-model.md` sections 2 and 3 and ADR-0003 govern it;
`architecture.toml` carries the maturity.
