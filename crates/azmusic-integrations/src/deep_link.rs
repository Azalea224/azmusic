// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Links that open the app at a particular place.
//!
//! Three forms are accepted, all ending in a YouTube Music web address:
//!
//! - `azmusic://open?url=<percent-encoded address>`
//! - `youtubemusic://open?url=<percent-encoded address>`, kept so links made
//!   for the Electron app this project replaces keep working
//! - the web address itself, `https://music.youtube.com/...`, so the app can
//!   be registered as a handler or given a link on the command line

use url::Url;

/// The only web host a link may point at.
const ALLOWED_HOST: &str = "music.youtube.com";

/// The URL schemes the app registers for.
pub const SCHEMES: [&str; 2] = ["azmusic", "youtubemusic"];

/// Extracts the web address a link asks the app to open.
///
/// Returns `None` for anything that is not one of the accepted forms or does
/// not point at exactly `https://music.youtube.com`. Links arrive from other
/// programs, so they are untrusted input: a look-alike host such as
/// `music.youtube.com.example.net` is rejected.
pub fn parse(link: &str) -> Option<Url> {
    let url = Url::parse(link.trim()).ok()?;
    let target = if SCHEMES.contains(&url.scheme()) {
        if url.host_str() != Some("open") {
            return None;
        }
        let (_, inner) = url.query_pairs().find(|(key, _)| key == "url")?;
        Url::parse(&inner).ok()?
    } else {
        url
    };
    let allowed = target.scheme() == "https"
        && target.host_str() == Some(ALLOWED_HOST)
        && target.port().is_none()
        && target.username().is_empty()
        && target.password().is_none();
    allowed.then_some(target)
}

/// Finds the first deep link among command-line arguments.
pub fn from_args<I, S>(args: I) -> Option<Url>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().find_map(|arg| parse(arg.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATCH: &str = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";

    #[test]
    fn accepts_all_three_forms() {
        let encoded = "https%3A%2F%2Fmusic.youtube.com%2Fwatch%3Fv%3DdQw4w9WgXcQ";
        for link in [
            format!("youtubemusic://open?url={encoded}"),
            format!("azmusic://open?url={encoded}"),
            WATCH.to_owned(),
        ] {
            assert_eq!(
                parse(&link).map(String::from).as_deref(),
                Some(WATCH),
                "{link}"
            );
        }
    }

    #[test]
    fn rejects_other_hosts_and_schemes() {
        for link in [
            "azmusic://open?url=https%3A%2F%2Fexample.com%2F",
            "azmusic://open?url=https%3A%2F%2Fmusic.youtube.com.example.net%2Fwatch",
            "azmusic://open?url=http%3A%2F%2Fmusic.youtube.com%2Fwatch",
            "azmusic://open?url=https%3A%2F%2Fuser%40music.youtube.com%2F",
            "azmusic://open?url=javascript%3Aalert(1)",
            "azmusic://settings?url=https%3A%2F%2Fmusic.youtube.com%2F",
            "azmusic://open",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "file:///etc/passwd",
            "not a link",
            "",
        ] {
            assert_eq!(parse(link), None, "{link} should be rejected");
        }
    }

    #[test]
    fn finds_a_link_among_arguments() {
        let args = [
            "azmusic",
            "--verbose",
            WATCH,
            "https://music.youtube.com/explore",
        ];
        assert_eq!(from_args(args).map(String::from).as_deref(), Some(WATCH));
        assert_eq!(from_args(["azmusic", "--verbose"]), None);
    }
}
