//! What a session is called: a short description of the client that signed in,
//! until its user gives it a name of their own.
//!
//! A `User-Agent` is read here and never kept. It carries versions and build
//! numbers that identify a browser far more closely than its owner needs in
//! order to recognise it.

/// The longest name a session may be given, in characters.
pub const SESSION_NAME_MAX_CHARS: usize = 64;

/// What a client that says nothing recognisable is called.
const UNKNOWN: &str = "Unknown device";

/// Browsers by the token only they send, the most specific first: nearly every
/// browser also claims to be Chrome, and Chrome to be Safari.
const BROWSERS: &[(&str, &str)] = &[
    ("Edg/", "Edge"),
    ("EdgA/", "Edge"),
    ("EdgiOS/", "Edge"),
    ("OPR/", "Opera"),
    ("SamsungBrowser/", "Samsung Internet"),
    ("Firefox/", "Firefox"),
    ("FxiOS/", "Firefox"),
    ("CriOS/", "Chrome"),
    ("Chrome/", "Chrome"),
    ("Safari/", "Safari"),
];

/// Systems by a token in the platform part, the most specific first: Android
/// also says Linux, and iOS also says Mac OS X.
const SYSTEMS: &[(&str, &str)] = &[
    ("iPhone", "iOS"),
    ("iPad", "iPadOS"),
    ("Android", "Android"),
    ("Windows", "Windows"),
    ("CrOS", "ChromeOS"),
    ("Mac OS X", "macOS"),
    ("Linux", "Linux"),
];

/// A short description of the client that sent `user_agent`, such as "Firefox
/// on Linux" or "Beam for Android". Made only of the words above, so nothing
/// the client wrote is ever stored.
#[must_use]
pub fn describe_client(user_agent: Option<&str>) -> String {
    let user_agent = user_agent.unwrap_or_default();
    // What `beam-client-core` sends: `Beam/1.2.3 (Android)`.
    if user_agent.starts_with("Beam/") {
        let system = ["Android", "iOS", "macOS"]
            .into_iter()
            .find(|system| user_agent.contains(&format!("({system})")));
        return system.map_or_else(
            || "Beam app".to_owned(),
            |system| format!("Beam for {system}"),
        );
    }
    let find = |names: &[(&str, &'static str)]| {
        names
            .iter()
            .find(|(token, _)| user_agent.contains(token))
            .map(|(_, name)| *name)
    };
    match (find(BROWSERS), find(SYSTEMS)) {
        (Some(browser), Some(system)) => format!("{browser} on {system}"),
        (Some(name), None) | (None, Some(name)) => name.to_owned(),
        (None, None) => UNKNOWN.to_owned(),
    }
}

/// `name`, or `name (2)` and so on: the first that `taken` does not hold, so
/// two phones of one model are told apart before anybody renames either.
#[must_use]
pub fn distinct_name(name: &str, taken: &[String]) -> String {
    let is_free = |candidate: &str| !taken.iter().any(|name| name == candidate);
    if is_free(name) {
        return name.to_owned();
    }
    // One more candidate than there are names taken, so one is always free.
    (2..taken.len() + 2)
        .map(|number| format!("{name} ({number})"))
        .find(|candidate| is_free(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// Why a name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidSessionName {
    #[error("a device needs a name")]
    Blank,
    #[error("a device name is at most {SESSION_NAME_MAX_CHARS} characters")]
    TooLong,
    #[error("a device name cannot hold a line break or other control character")]
    ControlCharacter,
}

/// `raw` as a user's own name for a session, trimmed.
///
/// # Errors
///
/// [`InvalidSessionName`], naming the first rule it breaks.
pub fn parse_session_name(raw: &str) -> Result<String, InvalidSessionName> {
    let name = raw.trim();
    if name.is_empty() {
        Err(InvalidSessionName::Blank)
    } else if name.chars().count() > SESSION_NAME_MAX_CHARS {
        Err(InvalidSessionName::TooLong)
    } else if name.chars().any(char::is_control) {
        Err(InvalidSessionName::ControlCharacter)
    } else {
        Ok(name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real `User-Agent`s, each of which also names a browser or a system it is
    /// not.
    #[test]
    fn a_client_is_described_by_its_browser_and_system() {
        for (user_agent, expected) in [
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
                "Firefox on Linux",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0",
                "Edge on Windows",
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
                "Chrome on Android",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1",
                "Safari on iOS",
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15",
                "Safari on macOS",
            ),
            ("Beam/1.2.3 (Android)", "Beam for Android"),
            ("Beam/1.2.3 (iOS)", "Beam for iOS"),
            ("Beam/1.2.3", "Beam app"),
            ("curl/8.9.1", "Unknown device"),
        ] {
            assert_eq!(describe_client(Some(user_agent)), expected, "{user_agent}");
        }
        assert_eq!(describe_client(None), "Unknown device");
    }

    #[test]
    fn a_taken_name_is_numbered_from_two_and_a_gap_is_filled() {
        let taken = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        for (names, expected) in [
            (vec![], "TV"),
            (vec!["Phone"], "TV"),
            (vec!["TV"], "TV (2)"),
            (vec!["TV", "TV (2)"], "TV (3)"),
            (vec!["TV", "TV (3)"], "TV (2)"),
        ] {
            assert_eq!(distinct_name("TV", &taken(&names)), expected, "{names:?}");
        }
    }

    #[test]
    fn a_users_own_name_is_trimmed_and_bounded() {
        let longest = "x".repeat(SESSION_NAME_MAX_CHARS);
        assert_eq!(parse_session_name("  Den TV "), Ok("Den TV".to_owned()));
        assert_eq!(parse_session_name(&longest), Ok(longest.clone()));
        assert_eq!(parse_session_name("  "), Err(InvalidSessionName::Blank));
        assert_eq!(
            parse_session_name(&format!("{longest}x")),
            Err(InvalidSessionName::TooLong)
        );
        assert_eq!(
            parse_session_name("Den\nTV"),
            Err(InvalidSessionName::ControlCharacter)
        );
    }
}
