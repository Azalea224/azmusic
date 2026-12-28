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
use std::path::{Path, PathBuf};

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

/// The cookies of a `Cookie` header as a Netscape-format cookies file,
/// which is the form yt-dlp takes them in. `expires` is the time, in
/// seconds since 1970, the file says they last until.
fn cookies_txt(header: &str, expires: u64) -> String {
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    for cookie in from_header(header) {
        // A cookie named `__Host-` belongs to one host and no others.
        let (domain, subdomains) = if cookie.name.starts_with("__Host-") {
            ("www.youtube.com", "FALSE")
        } else {
            (".youtube.com", "TRUE")
        };
        text.push_str(&format!(
            "{domain}\t{subdomains}\t/\tTRUE\t{expires}\t{}\t{}\n",
            cookie.name, cookie.value
        ));
    }
    text
}

/// How long the file says its cookies last. It is removed long before.
const FILE_LIFETIME: u64 = 24 * 60 * 60;

/// A cookies file written for one call of the stream resolver, and
/// removed when this is dropped. Only the user can read it.
pub(crate) struct CookieFile {
    path: PathBuf,
}

impl CookieFile {
    /// Writes the cookies of `header` to a new file in `dir`, making the
    /// directory if need be. `now` is the time in seconds since 1970.
    pub(crate) fn write(dir: &Path, header: &str, now: u64) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);

        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        sweep_once(dir);
        let name = format!(
            "yt-dlp-{}-{}.txt",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = dir.join(name);
        // One left by a run that was killed, with this run's number.
        let _ = std::fs::remove_file(&path);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        // From here on the file is removed whatever happens.
        let written = Self { path };
        file.write_all(cookies_txt(header, now + FILE_LIFETIME).as_bytes())?;
        Ok(written)
    }

    /// Where the file is.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// The number of the azmusic that made something of this name: a cookie
/// file, or the folder a browser is read in (`browser`).
fn writer_of(name: &str) -> Option<u32> {
    let (process, count) = name
        .strip_prefix("yt-dlp-")
        .and_then(|name| name.strip_suffix(".txt"))
        .or_else(|| name.strip_prefix(BROWSER_FOLDER))?
        .split_once('-')?;
    count.parse::<u64>().ok()?;
    process.parse().ok()
}

/// What the name of a folder a browser is read in starts with. The number
/// of the azmusic that made it follows, and a count.
pub(crate) const BROWSER_FOLDER: &str = "browser-";

/// Once for each run, before it first puts cookies into a file: removes
/// what a run that was killed left behind ([`sweep`]).
pub(crate) fn sweep_once(dir: &Path) {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| sweep(dir));
}

/// Removes the cookie files of runs of azmusic that are no longer there,
/// and the folders such a run was reading a browser in.
///
/// Both are removed when their call ends, but nothing is when azmusic is
/// killed: they then stayed until the user logged out, the file with the
/// sign-in in it and the folder with every cookie of the browser. Another
/// azmusic that is running keeps its own.
fn sweep(dir: &Path) {
    let running = |process: u32| Path::new("/proc").join(process.to_string()).exists();
    // With no way to tell who is running, nothing is taken for left
    // behind.
    if !running(std::process::id()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(writer_of)
            .is_some_and(|process| !running(process))
        {
            let path = entry.path();
            // A link is removed as the link it is, like a file.
            let _ = std::fs::remove_file(&path).or_else(|_| std::fs::remove_dir_all(&path));
        }
    }
}

impl Drop for CookieFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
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

    #[test]
    fn a_header_becomes_a_cookies_file_yt_dlp_can_read() {
        let text = cookies_txt(
            "SAPISID=abc/def; __Secure-3PSID=x.y; __Host-A=1",
            1_900_000_000,
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "# Netscape HTTP Cookie File",
                ".youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tabc/def",
                ".youtube.com\tTRUE\t/\tTRUE\t1900000000\t__Secure-3PSID\tx.y",
                "www.youtube.com\tFALSE\t/\tTRUE\t1900000000\t__Host-A\t1",
            ]
        );
        // And reads back as the header it was made from.
        let header = cookie_header(&text, NOW).expect("a cookies file");
        assert_eq!(header, "SAPISID=abc/def; __Secure-3PSID=x.y; __Host-A=1");
    }

    #[test]
    fn what_a_run_that_is_gone_left_of_cookies_is_cleared_away() {
        let dir = std::env::temp_dir().join(format!("azmusic-cookie-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("made");
        // No process has a number this high.
        let gone = "yt-dlp-4000000000-3.txt";
        let own = format!("yt-dlp-{}-7.txt", std::process::id());
        // The first process of the system is always there.
        let kept = [
            own.as_str(),
            "yt-dlp-1-0.txt",
            "yt-dlp-x-1.txt",
            "notes.txt",
        ];
        for name in kept.iter().chain([&gone]) {
            std::fs::write(dir.join(name), "").expect("written");
        }
        // So is the folder it was reading a browser in, with all it holds.
        let folder = |process: u32| dir.join(format!("{BROWSER_FOLDER}{process}-0"));
        let folders = [folder(4_000_000_000), folder(1), folder(std::process::id())];
        for folder in &folders {
            std::fs::create_dir(folder).expect("made");
            std::fs::write(folder.join("cookies.txt"), "every site's").expect("written");
        }
        sweep(&dir);
        assert!(!dir.join(gone).exists());
        for name in kept {
            assert!(dir.join(name).exists(), "{name}");
        }
        assert_eq!(folders.map(|folder| folder.exists()), [false, true, true]);
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn the_cookies_file_is_private_and_removed_when_done_with() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("azmusic-cookie-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = {
            let file = CookieFile::write(&dir.join("made"), "SAPISID=abc", NOW).expect("written");
            let path = file.path().to_owned();
            let mode = |path: &Path| {
                std::fs::metadata(path)
                    .expect("exists")
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(&dir.join("made")), 0o700);
            let text = std::fs::read_to_string(&path).expect("readable");
            assert!(text.contains("\tSAPISID\tabc\n"));

            // A second one does not take the first one's place.
            let other = CookieFile::write(&dir.join("made"), "SAPISID=abc", NOW).expect("written");
            assert_ne!(other.path(), path);
            path
        };
        assert!(!path.exists(), "removed when dropped");
        assert_eq!(
            std::fs::read_dir(dir.join("made"))
                .expect("the directory stays")
                .count(),
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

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
