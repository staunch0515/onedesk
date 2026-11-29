//! Stage 2 (身-24, 插-16, 插-19; design §12.3): the official publisher's identity card — an organisation's card, only
//! its public part — built into the main process. The plugins that come with OneDesk are shown as its, and their id
//! prefixes are its. The organisation “OneDesk” (root F1BB 35D5 1D9E 5FA9 F17C 9046 7C43 B7FC), made by the user on
//! 2026-11-29 (design §19 step 5); its exported card is `official.odid` next to this file.

/// The official organisation's card file (`.odid`, format 2), as text.
pub const CARD: Option<&str> = Some(include_str!("official.odid"));

/// Configured as this: no official publisher at all (tests whose plugins use the official prefix).
pub const NONE: &str = "";

/// Stage 3 (§0.4, §8.6): the official release place — the folder on the web holding the official `releases.json`.
/// The user's public GitHub repository `onedesk-releases` with GitHub Pages (design §0.4; made 2026-11-29).
pub const LISTING: Option<&str> = Some("https://staunch0515.github.io/onedesk-releases/");

/// The official release place: none when the official publisher is configured away ([`NONE`]) or there is none yet.
pub fn listing(configured: Option<&str>) -> Option<String> {
    if configured == Some(NONE) {
        return None;
    }
    LISTING.map(String::from)
}

/// The official root fingerprint: the configured one (tests; [`NONE`]: none), else the built-in card's.
pub fn root(configured: Option<&str>) -> Option<String> {
    if let Some(c) = configured {
        return (c != NONE).then(|| c.to_string());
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

#[cfg(test)]
mod tests {
    #[test]
    fn the_built_in_card_is_the_official_organisation() {
        assert_eq!(super::root(None).as_deref(), Some("F1BB 35D5 1D9E 5FA9 F17C 9046 7C43 B7FC"));
        assert_eq!(super::root(Some("X")).as_deref(), Some("X"));
        assert_eq!(super::root(Some(super::NONE)), None);
        assert_eq!(super::listing(None).as_deref(), Some("https://staunch0515.github.io/onedesk-releases/"));
        assert_eq!(super::listing(Some(super::NONE)), None);
    }
}
