//! OneDesk's file formats (kernel design K9, K10; stage 1 §3): what goes to other people, other programs and other
//! devices — packages, letters and replies, identity cards, plugin package signatures — and the one strict zip reader.
//! The reference implementation of the public specification (`docs/book-spec/book-spec.md`): where the two differ, the
//! specification is changed first (R8).
//!
//! Pure reading, writing and checking of bytes: no database, no sandbox, no async runtime, no protocol types, no
//! keychain (a private key stays with whoever implements [`keys::Signer`]). Knows no plugin.
//!
//! The rules of every format (R1–R8, kernel design K10): an integer `format`; a newer one is refused as `tooNew`; within
//! a format only optional keys are added and unknown ones are ignored; signatures cover the bytes as they are; a format
//! sent out never changes its meaning; older formats are read, never written, their code frozen and guarded by samples.

pub mod algorithms;
pub mod ballot;
pub mod b32;
pub mod call;
pub mod boxfile;
pub mod card;
pub mod card2;
pub mod doc;
pub mod envelope;
pub mod error;
pub mod identity;
pub mod journal;
pub mod keyfile;
pub mod keys;
pub mod package;
pub mod readable;
pub mod plugin;
pub mod postmark;
pub mod proof;
#[cfg(feature = "tsa")]
pub mod tsa;
pub mod recovery;
pub mod seal;
pub mod share;
pub mod sigfile;
pub mod zip;
pub mod releases;
#[cfg(test)]
mod rotation_tests;

pub use error::{FormatError, Reason};
pub use sigfile::Signing;
