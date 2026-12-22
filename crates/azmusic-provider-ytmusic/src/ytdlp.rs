// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolving streams by running `yt-dlp`.
//!
//! STATUS: the command line and the output parsing are covered by tests
//! against a recorded sample, but this has not yet been run against live
//! YouTube from this codebase. That check is the first task of milestone 1.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use azmusic_model::TrackId;
use azmusic_provider::{
    AudioQuality, ProviderError, ResolveOptions, Result, StreamDescriptor, StreamResolver,
};
use serde::Deserialize;
use tokio::process::Command;
use url::Url;

use crate::{is_video_id, watch_url};

/// Finds audio streams by running the `yt-dlp` program.
#[derive(Debug, Clone)]
pub struct YtDlpResolver {
    program: PathBuf,
    cookies_file: Option<PathBuf>,
}

impl YtDlpResolver {
    /// Uses the `yt-dlp` found on `PATH`.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("yt-dlp"),
            cookies_file: None,
        }
    }

    /// Uses a specific `yt-dlp` executable, such as one azmusic downloaded
    /// and keeps updated itself.
    #[must_use]
    pub fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = program.into();
        self
    }

    /// Passes a Netscape-format cookies file, so streams resolve as the
    /// signed-in user.
    #[must_use]
    pub fn with_cookies_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.cookies_file = Some(path.into());
        self
    }

    /// The arguments for one resolve call. Separate from running the program
    /// so it can be tested.
    fn args(&self, track: &TrackId, options: &ResolveOptions) -> Vec<String> {
        let format = match options.quality {
            AudioQuality::Low => "worstaudio/bestaudio/best",
            AudioQuality::Normal => "bestaudio[abr<=160]/bestaudio/best",
            AudioQuality::High => "bestaudio/best",
        };
        let mut args: Vec<String> = [
            "--dump-single-json",
            "--no-playlist",
            "--no-warnings",
            "--no-progress",
            "--format",
            format,
        ]
        .map(String::from)
        .into();
        if let Some(cookies) = &self.cookies_file {
            args.push("--cookies".into());
            args.push(cookies.to_string_lossy().into_owned());
        }
        // Everything after "--" is a URL, never an option.
        args.push("--".into());
        args.push(watch_url(track));
        args
    }
}

impl Default for YtDlpResolver {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl StreamResolver for YtDlpResolver {
    fn name(&self) -> &str {
        "yt-dlp"
    }

    async fn version(&self) -> Result<Option<String>> {
        let output = Command::new(&self.program)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| not_runnable(&self.program, &e))?;
        let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((!version.is_empty()).then_some(version))
    }

    async fn resolve(&self, track: &TrackId, options: &ResolveOptions) -> Result<StreamDescriptor> {
        if !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        let output = Command::new(&self.program)
            .args(self.args(track, options))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| not_runnable(&self.program, &e))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let error = classify_failure(&stderr);
            // The interface shows the short, sorted error. yt-dlp's own
            // words go to the log, because they say what to do about it.
            tracing::warn!(
                %track,
                shown_as = %error,
                yt_dlp_said = %error_lines(&stderr),
                "yt-dlp could not find the stream"
            );
            return Err(error);
        }
        parse_output(&output.stdout)
    }
}

fn not_runnable(program: &std::path::Path, error: &std::io::Error) -> ProviderError {
    ProviderError::Other(format!(
        "could not run {}: {error}. Install yt-dlp, or set its location in Settings.",
        program.display()
    ))
}

/// What yt-dlp reported, for the log: its `ERROR:` lines, or failing that
/// its last line, on one line and cut to a sensible length.
fn error_lines(stderr: &str) -> String {
    const LIMIT: usize = 600;
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("ERROR"))
        .collect();
    let text = if errors.is_empty() {
        lines.last().copied().unwrap_or("(nothing)").to_owned()
    } else {
        errors.join(" | ")
    };
    match text.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// Turns yt-dlp's error text into the error the interface should show.
fn classify_failure(stderr: &str) -> ProviderError {
    let text = stderr.to_lowercase();
    let last_line = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if text.contains("sign in to confirm") || text.contains("login required") {
        ProviderError::AuthRequired
    } else if text.contains("http error 429") || text.contains("too many requests") {
        ProviderError::RateLimited
    } else if text.contains("video unavailable")
        || text.contains("private video")
        || text.contains("not available in your country")
        || text.contains("premium")
    {
        ProviderError::Unplayable(last_line.to_owned())
    } else if text.contains("unable to download")
        || text.contains("timed out")
        || text.contains("name or service not known")
        || text.contains("temporary failure in name resolution")
    {
        ProviderError::Network(last_line.to_owned())
    } else {
        // Most often: YouTube changed something and yt-dlp needs updating.
        ProviderError::Incompatible(last_line.to_owned())
    }
}

/// The fields we read from `yt-dlp --dump-single-json`.
#[derive(Debug, Deserialize)]
struct Dump {
    url: Option<String>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    acodec: Option<String>,
    abr: Option<f64>,
    duration: Option<f64>,
    /// Present instead of the top-level fields in some yt-dlp versions.
    #[serde(default)]
    requested_downloads: Vec<Download>,
}

#[derive(Debug, Deserialize)]
struct Download {
    url: Option<String>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    acodec: Option<String>,
    abr: Option<f64>,
}

fn parse_output(stdout: &[u8]) -> Result<StreamDescriptor> {
    let dump: Dump = serde_json::from_slice(stdout)
        .map_err(|e| ProviderError::Incompatible(format!("unreadable yt-dlp output: {e}")))?;
    let fallback = dump.requested_downloads.into_iter().next();
    let (url, headers, codec, abr) = match (dump.url, fallback) {
        (Some(url), _) => (url, dump.http_headers, dump.acodec, dump.abr),
        (
            None,
            Some(Download {
                url: Some(url),
                http_headers,
                acodec,
                abr,
            }),
        ) => (url, http_headers, acodec, abr),
        _ => {
            return Err(ProviderError::Incompatible(
                "yt-dlp output has no stream URL".into(),
            ));
        }
    };
    let expires_at = expiry_of(&url);
    Ok(StreamDescriptor {
        url,
        headers,
        codec: codec.filter(|c| c != "none"),
        bitrate_kbps: abr
            .filter(|b| b.is_finite() && *b > 0.0)
            .map(|b| b.round() as u32),
        duration: dump
            .duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(Duration::from_secs_f64),
        expires_at,
    })
}

/// Stream URLs carry their expiry as an `expire=<unix seconds>` parameter.
fn expiry_of(stream_url: &str) -> Option<SystemTime> {
    let url = Url::parse(stream_url).ok()?;
    let (_, value) = url.query_pairs().find(|(key, _)| key == "expire")?;
    Some(UNIX_EPOCH + Duration::from_secs(value.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> TrackId {
        "ytmusic:dQw4w9WgXcQ".parse().expect("valid id")
    }

    #[test]
    fn builds_a_safe_command_line() {
        let resolver = YtDlpResolver::new().with_cookies_file("/tmp/cookies.txt");
        let args = resolver.args(
            &track(),
            &ResolveOptions {
                quality: AudioQuality::High,
            },
        );
        assert_eq!(
            args,
            [
                "--dump-single-json",
                "--no-playlist",
                "--no-warnings",
                "--no-progress",
                "--format",
                "bestaudio/best",
                "--cookies",
                "/tmp/cookies.txt",
                "--",
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            ]
        );
    }

    #[test]
    fn reads_the_stream_from_the_dump() {
        let json = br#"{
            "id": "dQw4w9WgXcQ",
            "title": "Example",
            "duration": 212.0,
            "url": "https://rr1---sn-example.googlevideo.com/videoplayback?expire=1790000000&itag=251",
            "http_headers": { "User-Agent": "Mozilla/5.0", "Accept": "*/*" },
            "acodec": "opus",
            "abr": 129.6,
            "ext": "webm"
        }"#;
        let stream = parse_output(json).expect("parses");
        assert!(stream.url.contains("itag=251"));
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("Mozilla/5.0")
        );
        assert_eq!(stream.codec.as_deref(), Some("opus"));
        assert_eq!(stream.bitrate_kbps, Some(130));
        assert_eq!(stream.duration, Some(Duration::from_secs(212)));
        assert_eq!(
            stream.expires_at,
            Some(UNIX_EPOCH + Duration::from_secs(1_790_000_000))
        );
        assert!(stream.is_expired(UNIX_EPOCH + Duration::from_secs(1_790_000_001)));
    }

    #[test]
    fn falls_back_to_requested_downloads() {
        let json = br#"{ "duration": 60, "requested_downloads": [
            { "url": "https://example.googlevideo.com/a", "acodec": "mp4a.40.2", "abr": 128 }
        ] }"#;
        let stream = parse_output(json).expect("parses");
        assert_eq!(stream.url, "https://example.googlevideo.com/a");
        assert_eq!(stream.codec.as_deref(), Some("mp4a.40.2"));
        assert_eq!(stream.expires_at, None);
    }

    #[test]
    fn reports_output_it_cannot_use() {
        assert!(matches!(
            parse_output(b"{}"),
            Err(ProviderError::Incompatible(_))
        ));
        assert!(matches!(
            parse_output(b"not json"),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn classifies_common_failures() {
        let check = |stderr: &str| classify_failure(stderr);
        assert!(matches!(
            check("ERROR: [youtube] x: Sign in to confirm you're not a bot"),
            ProviderError::AuthRequired
        ));
        assert!(matches!(
            check("ERROR: HTTP Error 429: Too Many Requests"),
            ProviderError::RateLimited
        ));
        assert!(matches!(
            check("ERROR: [youtube] x: Video unavailable"),
            ProviderError::Unplayable(_)
        ));
        assert!(matches!(
            check("ERROR: Unable to download webpage: timed out"),
            ProviderError::Network(_)
        ));
        assert!(matches!(
            check("ERROR: [youtube] x: nsig extraction failed"),
            ProviderError::Incompatible(_)
        ));
    }

    #[test]
    fn keeps_what_yt_dlp_said_for_the_log() {
        let stderr = "WARNING: something minor\n\
                      ERROR: [youtube] x: Sign in to confirm you\u{2019}re not a bot.\n\n";
        assert_eq!(
            error_lines(stderr),
            "ERROR: [youtube] x: Sign in to confirm you\u{2019}re not a bot."
        );
        // Without an ERROR line, the last thing it printed.
        assert_eq!(error_lines("first\nTraceback: boom\n"), "Traceback: boom");
        assert_eq!(error_lines(""), "(nothing)");
        assert!(error_lines(&format!("ERROR: {}", "x".repeat(2000))).len() < 700);
    }

    #[tokio::test]
    async fn a_missing_program_is_a_clear_error() {
        let resolver = YtDlpResolver::new().with_program("/nonexistent/yt-dlp");
        let error = resolver
            .resolve(&track(), &ResolveOptions::default())
            .await
            .expect_err("fails");
        assert!(error.to_string().contains("Install yt-dlp"), "{error}");
    }
}
