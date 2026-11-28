//! Stage 2 (身-24, 插-16, 插-19; design §12.3): the official publisher's identity card — an organisation's card, only
//! its public part — built into the main process. The plugins that come with OneDesk are shown as its, and their id
//! prefixes are its. `None` until the user has made the official organisation (design §16 step 9): then its exported
//! card's text goes here.

/// The official organisation's card file (`.odid`, format 2), as text.
pub const CARD: Option<&str> = None;

/// The official root fingerprint: the configured one (tests), else the built-in card's.
pub fn root(configured: Option<&str>) -> Option<String> {
    if let Some(c) = configured {
        return Some(c.to_string());
    }
    let text = CARD?;
    match onedesk_formats::card2::read_any(text.as_bytes()) {
        Ok(onedesk_formats::card2::AnyCard::V2(p)) if p.kind == "org" => Some(p.root),
        _ => {
            eprintln!("onedesk-host: the built-in official card cannot be read; no official identity");
            None
        }
    }
}
