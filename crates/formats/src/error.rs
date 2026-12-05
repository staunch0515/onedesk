//! Why a file is refused: a reason code (camelCase, the `reason` the kernel and the main process report) and an optional
//! detail. No text for people: the shell gives each reason its words (D219).

/// A refused file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    pub reason: Reason,
    pub detail: Option<String>,
}

/// What is wrong with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// "notZip"
    NotZip,
    /// "unsupported": encryption, zip64, several parts, a data descriptor or a compression method not allowed here.
    Unsupported,
    /// "corrupt": offsets, sizes or CRC-32 do not match.
    Corrupt,
    /// "unsafePath": a name that is not a plain relative path, or a link.
    UnsafePath,
    /// "duplicateEntry": the same name twice (also when only the letter case differs).
    Duplicate,
    /// "tooBig"
    TooBig,
    /// "missing" + what: "package.json", "manifest.json".
    Missing(&'static str),
    /// "badJson"
    BadJson,
    /// "schema" + which field.
    Schema(&'static str),
    /// "blobMismatch": a `blobs/<hash>` whose content has another SHA-256.
    BlobMismatch,
    /// "tooNew": a format newer than this reader knows (`what`: "package", "card", "signature").
    TooNew { what: &'static str, format: u64, known: u64 },
    /// "badSignature"
    BadSignature,
    /// "badCard"
    BadCard,
    /// "revokedDevice": signed by a device that was revoked by then (stage 2 §10.2 V6).
    RevokedDevice,
    /// "notMember": signed in an organisation's name without a membership that allows it (V3, V5).
    NotMember,
    /// "memberExpired": the membership was not valid when it was signed (V5).
    MemberExpired,
    /// "tooNew" (`what: alg`): a key, a signature or an envelope of an algorithm this reader does not know (7-0 §4.5,
    /// D599): made by a newer OneDesk, not a bad signature. The algorithm's name as written.
    TooNewAlg(String),
    /// "noLetter": a PDF (or something else) with no OneDesk letter in it (readable letters, §25.4 C1).
    NoLetter,
    /// "badPackage": what is embedded is not a letter that can be read (§25.4 C2).
    BadPackage,
    /// "notReadable": a letter addressed to people (sealed for them), not one made to be read by anyone (§25.4 C4).
    NotReadable,
    /// "proofMismatch": a proof record whose leaves or path do not lead to its root, or that is not of the original
    /// (or the earlier layer) it is checked against (7-0 §7, D620).
    ProofMismatch,
    /// "badProof": a proof record not written as spec §26.3 says (a field missing or of the wrong shape, leaves not in
    /// order, a step of a path, a seal that is not a version-2 block); what is wrong is named (D643 ⑤).
    BadProof(&'static str),
}

impl Reason {
    /// The reason code.
    pub fn code(&self) -> &'static str {
        match self {
            Reason::NotZip => "notZip",
            Reason::Unsupported => "unsupported",
            Reason::Corrupt => "corrupt",
            Reason::UnsafePath => "unsafePath",
            Reason::Duplicate => "duplicateEntry",
            Reason::TooBig => "tooBig",
            Reason::Missing(_) => "missing",
            Reason::BadJson => "badJson",
            Reason::Schema(_) => "schema",
            Reason::BlobMismatch => "blobMismatch",
            Reason::TooNew { .. } => "tooNew",
            Reason::BadSignature => "badSignature",
            Reason::BadCard => "badCard",
            Reason::RevokedDevice => "revokedDevice",
            Reason::NotMember => "notMember",
            Reason::MemberExpired => "memberExpired",
            Reason::TooNewAlg(_) => "tooNew",
            Reason::NoLetter => "noLetter",
            Reason::BadPackage => "badPackage",
            Reason::NotReadable => "notReadable",
            Reason::ProofMismatch => "proofMismatch",
            Reason::BadProof(_) => "badProof",
        }
    }

    /// Made by a newer OneDesk: a newer format, or an algorithm not known here (the reader is to be updated, the file
    /// is not to be called bad).
    pub fn is_too_new(&self) -> bool {
        matches!(self, Reason::TooNew { .. } | Reason::TooNewAlg(_))
    }
}

impl FormatError {
    pub fn new(reason: Reason) -> Self {
        FormatError { reason, detail: None }
    }

    pub fn with(reason: Reason, detail: impl Into<String>) -> Self {
        FormatError { reason, detail: Some(detail.into()) }
    }
}

impl From<Reason> for FormatError {
    fn from(reason: Reason) -> Self {
        FormatError::new(reason)
    }
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.detail {
            Some(d) => write!(f, "{}: {d}", self.reason.code()),
            None => f.write_str(self.reason.code()),
        }
    }
}

impl std::error::Error for FormatError {}
