// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning what the user brings from their browser into the `Cookie`
//! header a signed-in request carries.
//!
//! Two forms are taken: the header itself, copied from the browser's
//! developer tools, and a `cookies.txt` file in the Netscape format that
//! browser extensions and yt-dlp write. From a file only YouTube's own
//! cookies are kept; whatever else the file holds is never used.

use std::fmt;

/// The cookie the service signs requests with.
const SIGNING: &str = "SAPISID";

/// The same value under the name newer browsers send.
const SIGNING_SECURE: &str = "__Secure-3PAPISID";

/// Why what the user gave could not be used. The text never repeats a
/// cookie's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CookieError {
    /// Nothing that reads as cookies.
    NoCookies,
    /// Cookies, but none of YouTube's.
    NotYouTube,
    /// YouTube's cookies, but not those of a signed-in browser.
    NotSignedIn,
}

impl fmt::Display for CookieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoCookies => {
                "that is neither a cookies.txt file nor a Cookie header copied from a browser"
            }
            Self::NotYouTube => "the file holds no cookies for youtube.com",
            Self::NotSignedIn => {
                "these cookies are not from a browser signed in to YouTube Music \
                 (there is no SAPISID cookie)"
            }
        })
    }
}

/// One cookie.
#[derive(Clone, PartialEq, Eq)]
struct Cookie {
    name: String,
    value: String,
}

/// Whether a name and a value are safe to put in a header: no separators,
/// no control characters.
fn is_clean(name: &str, value: &str) -> bool {
    let plain = |text: &str| !text.chars().any(|c| c.is_control() || c == ';');
    !name.is_empty() && !name.contains(['=', ' ', ',']) && plain(name) && plain(value)
}

/// Whether a cookie file's domain column names YouTube.
fn is_youtube(domain: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    domain == "youtube.com" || domain.ends_with(".youtube.com")
}

/// The cookies in a Netscape-format file that belong to YouTube and have
/// not expired, and whether the text was such a file at all.
fn from_file(text: &str, now: u64) -> Option<(Vec<Cookie>, bool)> {
    let mut any = false;
    let mut cookies = Vec::new();
    for line in text.lines() {
        // A line can be marked as hidden from scripts; it is still a cookie.
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        // domain, subdomains, path, secure, expiry, name, value
        let [domain, _, _, _, expiry, name, value] = fields[..] else {
            continue;
        };
        any = true;
        let expired = expiry
            .trim()
            .parse::<u64>()
            .is_ok_and(|at| at != 0 && at < now);
        if is_youtube(domain) && !expired && is_clean(name, value) {
            cookies.push(Cookie {
                name: name.to_owned(),
                value: value.trim_end_matches('\r').to_owned(),
            });
        }
    }
    any.then_some((cookies, true))
}

/// The cookies in a `Cookie` header, with or without the header's name in
/// front.
fn from_header(text: &str) -> Vec<Cookie> {
    let text = text.trim();
    let text = match text.split_once(':') {
        Some((name, rest)) if name.trim().eq_ignore_ascii_case("cookie") => rest,
        _ => text,
    };
    if text.contains('\n') {
        return Vec::new();
    }
    text.split(';')
        .filter_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            is_clean(name, value).then(|| Cookie {
                name: name.to_owned(),
                value: value.to_owned(),
            })
        })
        .collect()
}

/// The `Cookie` header to sign in with, from a cookies file's contents or
/// from a header copied out of a browser.
///
/// `now` is the time in seconds since 1970, to leave out cookies that have
/// expired. The signing cookie comes first, which is where the request
/// library looks for it.
pub(crate) fn cookie_header(input: &str, now: u64) -> Result<String, CookieError> {
    let (mut cookies, was_file) = match from_file(input, now) {
        Some(found) => found,
        None => (from_header(input), false),
    };
    if cookies.is_empty() {
        return Err(if was_file {
            CookieError::NotYouTube
        } else {
            CookieError::NoCookies
        });
    }
    // A cookie given twice (for two paths, say) is sent once, the later
    // value winning.
    let mut unique: Vec<Cookie> = Vec::new();
    for cookie in cookies.drain(..) {
        match unique.iter_mut().find(|kept| kept.name == cookie.name) {
            Some(kept) => kept.value = cookie.value,
            None => unique.push(cookie),
        }
    }
    let value_of = |name: &str| {
        unique
            .iter()
            .find(|cookie| cookie.name == name && !cookie.value.is_empty())
            .map(|cookie| cookie.value.clone())
    };
    let signing = value_of(SIGNING)
        .or_else(|| value_of(SIGNING_SECURE))
        .ok_or(CookieError::NotSignedIn)?;

    let mut header = format!("{SIGNING}={signing}");
    for cookie in unique.iter().filter(|cookie| cookie.name != SIGNING) {
        header.push_str("; ");
        header.push_str(&cookie.name);
        header.push('=');
        header.push_str(&cookie.value);
    }
    // The request library reads the signing cookie up to a semicolon.
    if !header.contains(';') {
        header.push(';');
    }
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn file(lines: &[&str]) -> String {
        let mut text = String::from("# Netscape HTTP Cookie File\n# A comment\n\n");
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    #[test]
    fn a_cookies_file_gives_only_youtubes_cookies() {
        let text = file(&[
            ".youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsign/me",
            "#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSID\tsession",
            "music.youtube.com\tFALSE\t/\tTRUE\t0\tPREF\tf1=2",
            ".example.com\tTRUE\t/\tTRUE\t1900000000\tSECRET\tnot-yours",
            ".notyoutube.com\tTRUE\t/\tTRUE\t1900000000\tOTHER\tnor-this",
        ]);
        assert_eq!(
            cookie_header(&text, NOW).as_deref(),
            Ok("SAPISID=sign/me; SID=session; PREF=f1=2")
        );
    }

    #[test]
    fn expired_cookies_are_left_out() {
        let text = file(&[
            ".youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsign",
            ".youtube.com\tTRUE\t/\tTRUE\t1700000000\tOLD\tgone",
        ]);
        assert_eq!(cookie_header(&text, NOW).as_deref(), Ok("SAPISID=sign;"));
    }

    #[test]
    fn the_newer_name_of_the_signing_cookie_will_do() {
        let text = file(&[
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsession",
            ".youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tsign",
        ]);
        assert_eq!(
            cookie_header(&text, NOW).as_deref(),
            Ok("SAPISID=sign; SID=session; __Secure-3PAPISID=sign")
        );
    }

    #[test]
    fn a_header_is_taken_as_it_is_with_the_signing_cookie_first() {
        let expected = Ok("SAPISID=sign; SID=session; PREF=a=b");
        assert_eq!(
            cookie_header("SID=session; SAPISID=sign; PREF=a=b", NOW).as_deref(),
            expected
        );
        assert_eq!(
            cookie_header("Cookie: SID=session; SAPISID=sign; PREF=a=b\n", NOW).as_deref(),
            expected
        );
    }

    #[test]
    fn a_cookie_given_twice_is_sent_once() {
        let text = file(&[
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tfirst",
            ".youtube.com\tTRUE\t/music\tTRUE\t0\tSAPISID\tsecond",
        ]);
        assert_eq!(cookie_header(&text, NOW).as_deref(), Ok("SAPISID=second;"));
    }

    #[test]
    fn what_cannot_be_used_says_why_without_repeating_it() {
        assert_eq!(cookie_header("", NOW), Err(CookieError::NoCookies));
        assert_eq!(
            cookie_header("hello there", NOW),
            Err(CookieError::NoCookies)
        );
        assert_eq!(
            cookie_header("SID=session; PREF=1", NOW),
            Err(CookieError::NotSignedIn)
        );
        let others = file(&[".example.com\tTRUE\t/\tTRUE\t0\tSAPISID\thunter2"]);
        assert_eq!(cookie_header(&others, NOW), Err(CookieError::NotYouTube));
        for error in [
            CookieError::NoCookies,
            CookieError::NotYouTube,
            CookieError::NotSignedIn,
        ] {
            assert!(!error.to_string().contains("hunter2"));
        }
    }

    #[test]
    fn values_that_would_break_the_header_are_dropped() {
        let text = file(&[
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsign",
            ".youtube.com\tTRUE\t/\tTRUE\t0\tBAD\ta;b",
            ".youtube.com\tTRUE\t/\tTRUE\t0\tBAD NAME\tx",
        ]);
        assert_eq!(cookie_header(&text, NOW).as_deref(), Ok("SAPISID=sign;"));
    }
}
