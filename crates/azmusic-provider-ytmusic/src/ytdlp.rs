// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolving streams, and saving songs as files, by running `yt-dlp`.
//!
//! The command line and the output parsing are covered by tests against a
//! recorded sample. Whether it works against live YouTube can only be checked
//! from a home connection: `just probe "a song"`.
//!
//! A stream address is not usable the moment YouTube issues it. For a
//! listener who is not signed in to a paid account, YouTube answers "403
//! Forbidden" until the advert that would have played first could have been
//! skipped, typically five seconds. yt-dlp reports that moment as
//! `available_at` and its own downloader sleeps until then; so does
//! [`YtDlpResolver::resolve`], so the stream it returns can be opened at once.
//!
//! A song is saved by yt-dlp's own downloader ([`YtDlpResolver::download`]),
//! as the service has it: Opus in WebM or AAC in M4A, with nothing converted
//! and so no need for ffmpeg. The user's yt-dlp configuration stays in force,
//! as it does for streams, since that is where a sign-in or a proxy may be
//! set. What in it would keep a stream from being found is overruled
//! ([`OVERRULED_FOR_A_STREAM`]). What would keep a song from being saved, or
//! put something else beside it, is too; a conversion it asks for is made,
//! and what comes out of that is the file that is kept. Saving has only been
//! tried with
//! stand-ins for yt-dlp and with a real yt-dlp fetching a file from this
//! computer: never against YouTube (2026-12-25).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use azmusic_model::TrackId;
use azmusic_provider::{
    AudioQuality, ProviderError, Requirement, ResolveOptions, Result, SaveTarget, StreamDescriptor,
    StreamResolver,
};
use serde::Deserialize;
use tokio::process::Command;
use url::Url;

use crate::{is_video_id, requirements, saving, watch_url};

/// The longest `resolve` waits for a stream to become available. Far above
/// the few seconds YouTube asks for, so only a nonsensical time is cut short.
const MAX_AVAILABILITY_WAIT: Duration = Duration::from_secs(120);

/// How long yt-dlp gets to find a stream. It takes a few seconds, more on
/// a slow computer, where most of it is the JavaScript runtime's. yt-dlp
/// gives up on a silent connection by itself after twenty seconds and tries
/// again, so this leaves room for that to happen and still be mended, and
/// is an end to what would otherwise have none: a player waits for it.
///
/// The wait for [`Resolved::available_at`] comes after it and is not in it.
const RESOLVE_LIMIT: Duration = Duration::from_secs(60);

/// The most that is read of what yt-dlp says about a stream: a few hundred
/// kilobytes as a rule, and more where a configuration asks for comments.
const DUMP_LIMIT: usize = 16 * 1024 * 1024;

/// What of a yt-dlp configuration is overruled when a song is saved. The
/// configuration is read first, so these win.
///
/// The list was tried against yt-dlp 2026.12.12 itself, with a made-up
/// song in a file and no network (2026-12-25): every option is one it
/// knows, and a configuration with `--max-downloads 1`,
/// `--embed-thumbnail` and `--batch-file` no longer spoils a save.
const OVERRULED: [&str; 19] = [
    // These would leave the song out: pretending, a list of what was
    // fetched before, and filters meant for something else.
    "--no-simulate",
    "--no-download-archive",
    "--no-match-filters",
    "--no-break-match-filters",
    // A list of other addresses is fetched before this one, into a file
    // of the same name, and all of it as the account.
    "--no-batch-file",
    // A limit of one makes yt-dlp end as if it had failed, the song
    // saved. There is one song, so two is no limit.
    "--max-downloads",
    "2",
    // These would put other files beside it, or the song in pieces.
    "--no-write-thumbnail",
    // A picture cannot be put into every kind of file, and yt-dlp then
    // ends in an error with the song saved. The cover is fetched apart.
    "--no-embed-thumbnail",
    "--no-write-info-json",
    "--no-write-description",
    "--no-write-subs",
    "--no-write-auto-subs",
    "--no-split-chapters",
    "--no-keep-video",
    // This one asks the service for every comment, page by page.
    "--no-write-comments",
    // A command run on every download could move the file away.
    "--no-exec",
    // A browser's whole jar would be read, mixed with the account's
    // cookies and written into the file they were handed over in.
    "--no-cookies-from-browser",
    // Said for every call: the address may name a playlist too.
    "--no-playlist",
];

/// What of a yt-dlp configuration is overruled when a stream is looked
/// for: what is meant for the songs yt-dlp fetches, and would keep one from
/// being found, or have others than YouTube asked about it.
///
/// Tried against yt-dlp 2026.12.12 itself, with no network (2026-12-29).
const OVERRULED_FOR_A_STREAM: [&str; 9] = [
    // The song would be fetched, into the folder azmusic was started in.
    "--simulate",
    // yt-dlp ends well and says nothing of a song it once downloaded.
    "--no-download-archive",
    // These end it as if it had failed: a limit of one, which one song
    // reaches, and a filter meant for a list.
    "--max-downloads",
    "2",
    "--no-break-match-filters",
    // A list of other addresses is looked up as well, for every song.
    "--no-batch-file",
    // Another service is asked for every song, for a cut that is never
    // made, and the song is lost when that one does not answer.
    "--no-sponsorblock",
    // This one asks YouTube for every comment, page by page.
    "--no-write-comments",
    // Said for every call: the address may name a playlist too.
    "--no-playlist",
];

/// Finds audio streams by running the `yt-dlp` program.
#[derive(Debug, Clone)]
pub struct YtDlpResolver {
    program: PathBuf,
    cookies_file: Option<PathBuf>,
    /// How long finding one stream may take.
    resolve_limit: Duration,
    /// How long fetching one song into a file may take.
    download_limit: Duration,
}

impl YtDlpResolver {
    /// Uses the `yt-dlp` found on `PATH`.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("yt-dlp"),
            cookies_file: None,
            resolve_limit: RESOLVE_LIMIT,
            download_limit: saving::LIMIT,
        }
    }

    /// Uses a specific `yt-dlp` executable instead of the one on `PATH`.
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

    /// Gives finding a stream less time than [`RESOLVE_LIMIT`].
    #[cfg(test)]
    fn with_resolve_limit(mut self, limit: Duration) -> Self {
        self.resolve_limit = limit;
        self
    }

    /// Gives a download less time than [`saving::LIMIT`].
    #[cfg(test)]
    fn with_download_limit(mut self, limit: Duration) -> Self {
        self.download_limit = limit;
        self
    }

    /// The arguments for one resolve call. Separate from running the program
    /// so it can be tested.
    fn args(&self, track: &TrackId, options: &ResolveOptions) -> Vec<String> {
        let mut args: Vec<String> = OVERRULED_FOR_A_STREAM.map(String::from).into();
        if self.cookies_for(options).is_some() {
            // As in `OVERRULED`. Without a file of azmusic's the browser a
            // configuration names is the sign-in, and is left to it.
            args.push("--no-cookies-from-browser".into());
        }
        args.extend(
            [
                "--dump-single-json",
                "--no-warnings",
                "--no-progress",
                "--format",
                format_for(options.quality),
            ]
            .map(String::from),
        );
        self.finish_args(args, track, options)
    }

    /// The arguments for fetching a song into a file. yt-dlp is started in
    /// the folder the file is to go into, so that is `.` here, and the
    /// file is called `stem`, which is letters, digits and `-` only
    /// ([`SaveTarget::new`]), with the extension of what was fetched.
    fn download_args(&self, track: &TrackId, stem: &str, options: &ResolveOptions) -> Vec<String> {
        let output = format!("{stem}.%(ext)s");
        let mut args: Vec<String> = OVERRULED.map(String::from).into();
        args.extend(
            [
                "--no-warnings",
                "--no-progress",
                "--format",
                format_for(options.quality),
                "--paths",
                "home:.",
                "--paths",
                "temp:.",
                "--output",
                &output,
                // Said once the file has its last name, after whatever a
                // configuration had done to it, with the song it is: a
                // configuration can make yt-dlp fetch another one.
                "--print",
                saving::SAID,
            ]
            .map(String::from),
        );
        self.finish_args(args, track, options)
    }

    /// The cookies file for a call. The one a provider wrote for it comes
    /// before one given for every call.
    fn cookies_for<'a>(&'a self, options: &'a ResolveOptions) -> Option<&'a PathBuf> {
        options.cookies_file.as_ref().or(self.cookies_file.as_ref())
    }

    /// Adds what ends every command line: the cookies, if any, and the
    /// track's address.
    fn finish_args(
        &self,
        mut args: Vec<String>,
        track: &TrackId,
        options: &ResolveOptions,
    ) -> Vec<String> {
        if let Some(cookies) = self.cookies_for(options) {
            // Whole, since yt-dlp is not always started where azmusic is.
            let cookies = std::path::absolute(cookies).unwrap_or_else(|_| cookies.clone());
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

/// What yt-dlp is told to pick for a quality, as its `--format`: the
/// wish first, then any audio there is, then anything with sound in it.
/// A track whose streams do not include the wish still plays.
///
/// Which streams there are is YouTube's to say, by song, by listener and
/// by how yt-dlp asked, and it changes. As far as is known: Opus at about
/// 50, 70 and 130 to 160 kbit/s and AAC at 48 and 128 for everyone, and
/// both at 256 for a paying member whose sign-in is sent with the
/// request. So nothing here names a stream; it gives a ceiling in
/// yt-dlp's own measure (`abr`, the average bitrate in kbit/s) and leaves
/// the choice among what is under it to yt-dlp.
fn format_for(quality: AudioQuality) -> &'static str {
    match quality {
        // The best of the small streams, not the smallest of all: under
        // them the service has ones of some 30 kbit/s that its own web
        // app never plays. Where none is this small, the smallest.
        AudioQuality::Low => "bestaudio[abr<=64]/worstaudio/best",
        // What everyone is given. The ceiling only matters for a paying
        // member asked for as the account, who would otherwise get 256.
        AudioQuality::Normal => "bestaudio[abr<=160]/bestaudio/best",
        AudioQuality::High => "bestaudio/best",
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

    /// yt-dlp itself and the JavaScript runtime it would use. Found out
    /// by running them, never by asking YouTube.
    async fn requirements(&self) -> Vec<Requirement> {
        requirements::check(&self.program).await
    }

    async fn resolve(&self, track: &TrackId, options: &ResolveOptions) -> Result<StreamDescriptor> {
        if !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        let mut command = Command::new(&self.program);
        command.args(self.args(track, options));
        let finished = saving::finish(command, self.resolve_limit, DUMP_LIMIT)
            .await
            .map_err(|e| not_runnable(&self.program, &e))?;
        let Some(finished) = finished else {
            tracing::warn!(%track, "yt-dlp took too long to find the stream and was ended");
            return Err(ProviderError::Network(
                "yt-dlp took too long to find the song's audio".into(),
            ));
        };
        if !finished.status.success() {
            return Err(failed(
                track,
                &finished.stderr,
                "yt-dlp could not find the stream",
            ));
        }
        let resolved = parse_output(finished.stdout.as_bytes())?;
        tracing::debug!(
            %track,
            wished = ?options.quality,
            codec = resolved.stream.codec.as_deref().unwrap_or("unknown"),
            kbps = resolved.stream.bitrate_kbps,
            "yt-dlp found the stream"
        );
        if let Some(wait) = time_until(resolved.available_at, SystemTime::now()) {
            tracing::debug!(
                %track,
                seconds = wait.as_secs_f32(),
                "waiting for the stream to become available"
            );
            tokio::time::sleep(wait).await;
        }
        Ok(resolved.stream)
    }

    /// Fetches the song with yt-dlp's own downloader, which waits by
    /// itself until the service gives the stream out.
    async fn download(
        &self,
        track: &TrackId,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<PathBuf> {
        if !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        // Dropped last, once yt-dlp is gone.
        let place = saving::Workplace::new(target).map_err(|e| not_writable(&e))?;
        let args = self.download_args(track, &target.stem, options);
        let finished = saving::run(&self.program, &args, &place, self.download_limit)
            .await
            .map_err(|e| not_runnable(&self.program, &e))?;
        let Some(finished) = finished else {
            tracing::warn!(%track, "yt-dlp took too long to save the song and was ended");
            return Err(ProviderError::Network(format!(
                "the song was not there after {} minutes, and saving it was given up",
                self.download_limit.as_secs() / 60
            )));
        };
        if !finished.status.success() {
            return Err(failed(
                track,
                &finished.stderr,
                "yt-dlp could not save the song",
            ));
        }
        let Some((written, extension)) =
            saving::written(&finished.stdout, place.path(), &target.stem, track.raw())
        else {
            tracing::warn!(%track, "yt-dlp ended well and left no file of the song");
            return Err(ProviderError::Other(
                "yt-dlp did not save the song and did not say why. Its own configuration file \
                 may be what keeps it from it, with a limit on the size of a file for example."
                    .into(),
            ));
        };
        let Some(audio) = target.audio(&extension) else {
            tracing::warn!(%track, %extension, "yt-dlp saved something that is no audio file");
            return Err(ProviderError::Incompatible(
                "yt-dlp saved the song as a kind of file azmusic does not know".into(),
            ));
        };
        std::fs::rename(&written, &audio).map_err(|e| not_writable(&e))?;
        tracing::debug!(%track, wished = ?options.quality, %extension, "yt-dlp saved the song");
        Ok(audio)
    }
}

/// The error for a run of yt-dlp that failed. The interface shows the
/// short, sorted error. yt-dlp's own words go to the log, after `what`,
/// because they say what to do about it.
fn failed(track: &TrackId, stderr: &str, what: &str) -> ProviderError {
    let error = classify_failure(stderr);
    tracing::warn!(
        %track,
        shown_as = %error,
        yt_dlp_said = %error_lines(stderr),
        "{what}"
    );
    error
}

/// The error for a folder a song cannot be saved into.
fn not_writable(error: &std::io::Error) -> ProviderError {
    ProviderError::Other(format!("the song's file could not be written: {error}"))
}

/// How long to wait before a stream that becomes usable at `available_at`
/// can be opened, if at all.
fn time_until(available_at: Option<SystemTime>, now: SystemTime) -> Option<Duration> {
    let wait = available_at?.duration_since(now).ok()?;
    (!wait.is_zero()).then(|| wait.min(MAX_AVAILABILITY_WAIT))
}

/// The error for a yt-dlp that could not be started. One that is not
/// there is said in the words the notice about it uses
/// ([`requirements::GET_YT_DLP`]), so the user is told the same thing
/// whichever they meet first.
fn not_runnable(program: &std::path::Path, error: &std::io::Error) -> ProviderError {
    if error.kind() == std::io::ErrorKind::NotFound {
        ProviderError::Other(format!(
            "yt-dlp is missing, and azmusic needs it to find a song's audio. {}",
            requirements::GET_YT_DLP
        ))
    } else {
        ProviderError::Other(format!(
            "yt-dlp is there and could not be started ({}: {error}). {}",
            program.display(),
            requirements::GET_YT_DLP
        ))
    }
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
    available_at: Option<f64>,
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
    available_at: Option<f64>,
}

/// What one yt-dlp run found.
#[derive(Debug)]
struct Resolved {
    stream: StreamDescriptor,
    /// When the service starts serving the stream; before that it refuses
    /// requests for it. `None` when yt-dlp did not say, which means now.
    available_at: Option<SystemTime>,
}

fn parse_output(stdout: &[u8]) -> Result<Resolved> {
    let dump: Dump = serde_json::from_slice(stdout)
        .map_err(|e| ProviderError::Incompatible(format!("unreadable yt-dlp output: {e}")))?;
    let fallback = dump.requested_downloads.into_iter().next();
    let (url, headers, codec, abr, available_at) = match (dump.url, fallback) {
        (Some(url), _) => (
            url,
            dump.http_headers,
            dump.acodec,
            dump.abr,
            dump.available_at,
        ),
        (
            None,
            Some(Download {
                url: Some(url),
                http_headers,
                acodec,
                abr,
                available_at,
            }),
        ) => (url, http_headers, acodec, abr, available_at),
        _ => {
            return Err(ProviderError::Incompatible(
                "yt-dlp output has no stream URL".into(),
            ));
        }
    };
    let expires_at = expiry_of(&url);
    let available_at = available_at
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .and_then(|since_epoch| UNIX_EPOCH.checked_add(since_epoch));
    let stream = StreamDescriptor {
        url,
        headers,
        codec: codec.filter(|c| c != "none"),
        bitrate_kbps: abr
            .filter(|b| b.is_finite() && *b > 0.0)
            .map(|b| b.round() as u32),
        duration: dump
            .duration
            .filter(|d| *d > 0.0)
            .and_then(|d| Duration::try_from_secs_f64(d).ok()),
        expires_at,
        pieces: None,
        live: false,
        own_server: None,
    };
    Ok(Resolved {
        stream,
        available_at,
    })
}

/// The furthest off an expiry is believed. A stream address holds for
/// some hours; one that claims days is not saying when it stops working.
const FURTHEST_EXPIRY: Duration = Duration::from_secs(24 * 60 * 60);

/// Stream URLs carry their expiry as an `expire=<unix seconds>` parameter.
/// One that is no number, a time too far off to be told, or further off
/// than [`FURTHEST_EXPIRY`] is none: the stream is then trusted only as
/// long as one that says nothing.
fn expiry_of(stream_url: &str) -> Option<SystemTime> {
    let url = Url::parse(stream_url).ok()?;
    let (_, value) = url.query_pairs().find(|(key, _)| key == "expire")?;
    let expiry = UNIX_EPOCH.checked_add(Duration::from_secs(value.parse().ok()?))?;
    let furthest = SystemTime::now().checked_add(FURTHEST_EXPIRY)?;
    (expiry <= furthest).then_some(expiry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::tests::Scratch;

    fn track() -> TrackId {
        "ytmusic:dQw4w9WgXcQ".parse().expect("valid id")
    }

    #[test]
    fn an_expiry_days_off_is_not_believed() {
        let seconds = |from_now: u64| {
            (SystemTime::now() + Duration::from_secs(from_now))
                .duration_since(UNIX_EPOCH)
                .expect("after 1970")
                .as_secs()
        };
        let address = |expire: u64| format!("https://example.invalid/a?expire={expire}&itag=251");

        assert!(expiry_of(&address(seconds(6 * 60 * 60))).is_some());
        assert!(expiry_of(&address(seconds(3 * 24 * 60 * 60))).is_none());
        assert!(expiry_of(&address(seconds(50 * 365 * 24 * 60 * 60))).is_none());
        // One that has passed is still said: the stream is then asked
        // for afresh, which is right.
        assert!(expiry_of(&address(1_000_000_000)).is_some());
    }

    #[test]
    fn builds_a_safe_command_line() {
        let resolver = YtDlpResolver::new().with_cookies_file("/tmp/cookies.txt");
        let args = resolver.args(
            &track(),
            &ResolveOptions {
                quality: AudioQuality::High,
                ..ResolveOptions::default()
            },
        );
        assert_eq!(
            args,
            [
                "--simulate",
                "--no-download-archive",
                "--max-downloads",
                "2",
                "--no-break-match-filters",
                "--no-batch-file",
                "--no-sponsorblock",
                "--no-write-comments",
                "--no-playlist",
                "--no-cookies-from-browser",
                "--dump-single-json",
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
    fn each_quality_is_a_wish_with_something_to_fall_back_on() {
        let format = |quality| {
            let options = ResolveOptions {
                quality,
                ..ResolveOptions::default()
            };
            let args = YtDlpResolver::new().args(&track(), &options);
            let at = args
                .iter()
                .position(|arg| arg == "--format")
                .expect("a format is always given");
            assert_eq!(
                args.iter().filter(|arg| *arg == "--format").count(),
                1,
                "{args:?}"
            );
            args[at + 1].clone()
        };
        assert_eq!(
            format(AudioQuality::Low),
            "bestaudio[abr<=64]/worstaudio/best"
        );
        assert_eq!(
            format(AudioQuality::Normal),
            "bestaudio[abr<=160]/bestaudio/best"
        );
        assert_eq!(format(AudioQuality::High), "bestaudio/best");
        // What is asked for when nothing was chosen is Normal.
        assert_eq!(
            format(AudioQuality::default()),
            format(AudioQuality::Normal)
        );
        for quality in [AudioQuality::Low, AudioQuality::Normal, AudioQuality::High] {
            let format = format(quality);
            let choices: Vec<&str> = format.split('/').collect();
            // Whatever the wish, the last two choices take any audio and
            // then any stream at all, with no condition on either.
            assert_eq!(choices.last(), Some(&"best"), "{format}");
            let audio = choices[choices.len() - 2];
            assert!(audio == "bestaudio" || audio == "worstaudio", "{format}");
            // And nothing in it is more than a format for yt-dlp to read.
            assert!(
                format
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "[]<=/".contains(c)),
                "{format}"
            );
        }
    }

    #[test]
    fn a_cookies_file_written_for_the_call_is_the_one_passed() {
        let options = ResolveOptions {
            cookies_file: Some("/run/user/1000/azmusic/yt-dlp-1-0.txt".into()),
            ..ResolveOptions::default()
        };
        let cookies = |resolver: &YtDlpResolver| {
            let args = resolver.args(&track(), &options);
            let at = args.iter().position(|arg| arg == "--cookies");
            (
                args.iter().filter(|arg| *arg == "--cookies").count(),
                at.map(|at| args[at + 1].clone()),
            )
        };
        let expected = (1, Some("/run/user/1000/azmusic/yt-dlp-1-0.txt".to_owned()));
        assert_eq!(cookies(&YtDlpResolver::new()), expected);
        assert_eq!(
            cookies(&YtDlpResolver::new().with_cookies_file("/tmp/cookies.txt")),
            expected
        );
        // Asked for as nobody, nothing is passed.
        let plain = YtDlpResolver::new().args(&track(), &ResolveOptions::default());
        assert!(!plain.contains(&"--cookies".to_owned()));
        // yt-dlp writes what it read from a browser into the file it was
        // handed, every site's cookies. With no file a browser named in its
        // configuration is how somebody signed it in, and is left alone.
        let no_browser = "--no-cookies-from-browser".to_owned();
        let given = YtDlpResolver::new().args(&track(), &options);
        assert!(given.contains(&no_browser));
        assert!(!plain.contains(&no_browser));
    }

    /// Each was seen to keep a song from being found: a list of what was
    /// downloaded before makes yt-dlp print `null` and end well, and a
    /// limit of one download makes it end with 101.
    #[test]
    fn a_configuration_for_downloads_does_not_keep_a_song_from_playing() {
        let args = YtDlpResolver::new().args(&track(), &ResolveOptions::default());
        for overruled in [
            "--simulate",
            "--no-download-archive",
            "--no-break-match-filters",
            "--no-batch-file",
            "--no-sponsorblock",
            "--no-write-comments",
        ] {
            assert!(args.iter().any(|arg| arg == overruled), "{overruled}");
        }
        assert!(args.windows(2).any(|two| two == ["--max-downloads", "2"]));
    }

    #[test]
    fn reads_the_stream_from_the_dump() {
        let json = br#"{
            "id": "dQw4w9WgXcQ",
            "title": "Example",
            "duration": 212.0,
            "url": "https://rr1---sn-example.googlevideo.com/videoplayback?expire=1790000000&itag=251",
            "http_headers": { "User-Agent": "Mozilla/5.0", "Accept": "*/*",
                "Accept-Language": "en-us,en;q=0.5", "Sec-Fetch-Mode": "navigate" },
            "acodec": "opus",
            "abr": 129.6,
            "ext": "webm"
        }"#;
        let Resolved {
            stream,
            available_at,
        } = parse_output(json).expect("parses");
        assert_eq!(available_at, None);
        assert!(stream.url.contains("itag=251"));
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("Mozilla/5.0")
        );
        // These are all the headers yt-dlp sends by itself, and nobody is
        // signed in by one: the engine opens such a stream directly.
        assert!(!stream.needs_care());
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
            { "url": "https://example.googlevideo.com/a", "acodec": "mp4a.40.2", "abr": 128,
              "available_at": 1797936159 }
        ] }"#;
        let Resolved {
            stream,
            available_at,
        } = parse_output(json).expect("parses");
        assert_eq!(stream.url, "https://example.googlevideo.com/a");
        assert_eq!(stream.codec.as_deref(), Some("mp4a.40.2"));
        assert_eq!(stream.expires_at, None);
        assert_eq!(
            available_at,
            Some(UNIX_EPOCH + Duration::from_secs(1_797_936_159))
        );
    }

    #[test]
    fn reads_when_the_stream_becomes_available() {
        let at = |json: &[u8]| parse_output(json).expect("parses").available_at;
        assert_eq!(
            at(br#"{ "url": "https://example.googlevideo.com/a", "available_at": 1797936159 }"#),
            Some(UNIX_EPOCH + Duration::from_secs(1_797_936_159))
        );
        // A time that makes no sense is the same as none.
        assert_eq!(
            at(br#"{ "url": "https://example.googlevideo.com/a", "available_at": -5 }"#),
            None
        );
        assert_eq!(
            at(br#"{ "url": "https://example.googlevideo.com/a", "available_at": null }"#),
            None
        );
    }

    #[test]
    fn a_time_or_a_length_past_all_reckoning_is_the_same_as_none() {
        let read = |expire: &str| {
            let json = serde_json::json!({
                "url": format!("https://example.googlevideo.com/a?expire={expire}&itag=251"),
            });
            parse_output(json.to_string().as_bytes()).expect("parses")
        };
        let most = u64::MAX.to_string();
        let thirty_digits = "9".repeat(30);
        for expire in [
            &*most,
            "9223372036854775808",
            "-1",
            &*thirty_digits,
            "",
            "soon",
        ] {
            let stream = read(expire).stream;
            assert_eq!(stream.expires_at, None, "{expire}");
            assert!(stream.url.contains("itag=251"), "the stream is kept");
        }
        assert_eq!(read("0").stream.expires_at, Some(UNIX_EPOCH));

        // The other numbers yt-dlp passes on from the service.
        let found = parse_output(
            br#"{ "url": "https://example.googlevideo.com/a", "available_at": 1e19,
                  "duration": 1e300 }"#,
        )
        .expect("parses");
        assert_eq!(found.available_at, None);
        assert_eq!(found.stream.duration, None);
    }

    #[test]
    fn waits_only_for_a_time_still_to_come() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000);
        let after = |seconds| Some(now + Duration::from_secs(seconds));
        assert_eq!(time_until(after(5), now), Some(Duration::from_secs(5)));
        assert_eq!(time_until(after(0), now), None);
        assert_eq!(time_until(Some(now - Duration::from_secs(3)), now), None);
        assert_eq!(time_until(None, now), None);
        // A time absurdly far off is not waited out in full.
        assert_eq!(time_until(after(86_400), now), Some(MAX_AVAILABILITY_WAIT));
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

    #[test]
    fn builds_a_safe_command_line_for_saving() {
        let resolver = YtDlpResolver::new().with_cookies_file("/tmp/cookies.txt");
        let options = |quality| ResolveOptions {
            quality,
            ..ResolveOptions::default()
        };
        let args = resolver.download_args(&track(), "a1-b2", &options(AudioQuality::High));
        assert_eq!(
            args,
            [
                "--no-simulate",
                "--no-download-archive",
                "--no-match-filters",
                "--no-break-match-filters",
                "--no-batch-file",
                "--max-downloads",
                "2",
                "--no-write-thumbnail",
                "--no-embed-thumbnail",
                "--no-write-info-json",
                "--no-write-description",
                "--no-write-subs",
                "--no-write-auto-subs",
                "--no-split-chapters",
                "--no-keep-video",
                "--no-write-comments",
                "--no-exec",
                "--no-cookies-from-browser",
                "--no-playlist",
                "--no-warnings",
                "--no-progress",
                "--format",
                "bestaudio/best",
                "--paths",
                "home:.",
                "--paths",
                "temp:.",
                "--output",
                "a1-b2.%(ext)s",
                "--print",
                "after_move:%(id)s\t%(filepath)s",
                "--cookies",
                "/tmp/cookies.txt",
                "--",
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            ]
        );
        for quality in [AudioQuality::Low, AudioQuality::Normal] {
            let args = resolver.download_args(&track(), "a", &options(quality));
            let at = args.iter().position(|arg| arg == "--format").unwrap();
            assert_eq!(args[at + 1], format_for(quality));
        }
    }

    /// Somewhere to save a song as `abc`.
    fn target(scratch: &Scratch) -> SaveTarget {
        std::fs::create_dir_all(scratch.private()).unwrap();
        SaveTarget::new(scratch.private(), "abc").unwrap()
    }

    /// Saves the song with a stand-in for yt-dlp that runs `script`, which
    /// is started in the folder yt-dlp is to write into.
    ///
    /// `say` in a script prints a file's name as yt-dlp is told to: the
    /// song's id and a tab before it.
    async fn save_with(scratch: &Scratch, script: &str) -> Result<PathBuf> {
        let script = format!("say() {{ printf 'dQw4w9WgXcQ\\t%s\\n' \"$1\"; }}\n{script}");
        YtDlpResolver::new()
            .with_program(scratch.yt_dlp(&script))
            .download(&track(), &target(scratch), &ResolveOptions::default())
            .await
    }

    #[tokio::test]
    async fn a_song_is_saved_under_the_name_asked_for() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save");
        let saved = save_with(&scratch, "printf sound > abc.webm; say ./abc.webm")
            .await
            .unwrap();
        assert_eq!(saved, scratch.private().join("abc.webm"));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "sound");
        assert_eq!(scratch.left_behind(), 1, "the song and nothing else");
        assert_eq!(
            scratch.asked(),
            YtDlpResolver::new().download_args(&track(), "abc", &ResolveOptions::default())
        );

        // A configuration that converts and keeps what it converted from:
        // the file yt-dlp ended up with is the one kept. Saved again, it
        // takes the place of the one before.
        let script = "printf sound > abc.webm; printf music > abc.WEBM; printf pic > abc.png\n\
                      say abc.webm; say \"$PWD/abc.WEBM\"";
        let saved = save_with(&scratch, script).await.unwrap();
        assert_eq!(saved, scratch.private().join("abc.webm"));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "music");
        assert_eq!(scratch.left_behind(), 1);
    }

    #[tokio::test]
    async fn a_failed_save_says_why_and_leaves_nothing() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save-fails");
        let error = save_with(
            &scratch,
            "printf half > abc.webm.part; printf sound > abc.webm; say abc.webm\n\
             echo \"ERROR: [youtube] x: Sign in to confirm you're not a bot\" >&2; exit 1",
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ProviderError::AuthRequired), "{error}");
        assert_eq!(scratch.left_behind(), 0);

        // Ended well, and nothing there: a configuration can do that.
        let error = save_with(&scratch, "exit 0").await.unwrap_err();
        assert!(error.to_string().contains("configuration"), "{error}");
        assert_eq!(scratch.left_behind(), 0);
    }

    #[tokio::test]
    async fn a_file_with_another_name_or_place_is_not_taken() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save-hostile");
        let outside = scratch.0.join("abc.webm");
        for script in [
            // Somewhere else, said so, and under the name expected.
            format!("printf theirs > '{0}'; say '{0}'", outside.display()),
            // A link out of the folder.
            format!("ln -s '{}' abc.webm; say abc.webm", outside.display()),
            "printf sound > 'abc.we bm'; say 'abc.we bm'".into(),
            "printf sound > abc.part; say abc.part".into(),
            "printf sound > abc.webm.sh; say abc.webm.sh".into(),
            "printf sound > -rf; say -rf".into(),
            "mkdir abc.webm; say abc.webm".into(),
            // The file of another song than the one asked for.
            "printf sound > abc.webm; printf 'another0000\\t%s\\n' abc.webm".into(),
            // And a name with no song said before it.
            "printf sound > abc.webm; echo abc.webm".into(),
        ] {
            assert!(save_with(&scratch, &script).await.is_err(), "{script}");
            assert_eq!(scratch.left_behind(), 0, "{script}");
        }
        // Nor is it touched.
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "theirs");
    }

    /// A stand-in that starts a program of its own and never ends. It
    /// notes both numbers, then starts writing.
    fn hangs(scratch: &Scratch) -> String {
        format!(
            "sleep 300 &\necho \"$$ $!\" > '{0}.new'\nprintf half > abc.webm.part\n\
             mv '{0}.new' '{0}'\nwait",
            scratch.0.join("running").display()
        )
    }

    /// Whether every program [`hangs`] noted is gone, or only waiting to
    /// be cleared away by whoever inherited it. Looks for a while: a
    /// program that was ended takes a moment to go.
    async fn are_gone(scratch: &Scratch) -> bool {
        let noted = std::fs::read_to_string(scratch.0.join("running")).unwrap();
        let numbers: Vec<&str> = noted.split_whitespace().collect();
        assert_eq!(numbers.len(), 2, "{noted}");
        for _ in 0..500 {
            let runs = |number: &&str| {
                std::fs::read_to_string(format!("/proc/{number}/stat"))
                    .is_ok_and(|stat| !stat.contains(") Z "))
            };
            if !numbers.iter().any(runs) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_save_that_takes_too_long_is_ended_with_all_it_started() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save-hangs");
        let error = YtDlpResolver::new()
            .with_program(scratch.yt_dlp(&hangs(&scratch)))
            .with_download_limit(Duration::from_secs(1))
            .download(&track(), &target(&scratch), &ResolveOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(error, ProviderError::Network(_)), "{error}");
        assert_eq!(scratch.left_behind(), 0);
        assert!(are_gone(&scratch).await);
    }

    #[tokio::test]
    async fn a_save_nobody_waits_for_any_more_is_ended_with_all_it_started() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save-dropped");
        let resolver = YtDlpResolver::new().with_program(scratch.yt_dlp(&hangs(&scratch)));
        let (track, target, options) = (track(), target(&scratch), ResolveOptions::default());
        let started = async {
            while !scratch.0.join("running").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(scratch.left_behind(), 1, "it is at work");
        };
        tokio::select! {
            ended = resolver.download(&track, &target, &options) => panic!("{ended:?}"),
            () = started => {}
        }
        assert_eq!(scratch.left_behind(), 0);
        assert!(are_gone(&scratch).await);
    }

    #[tokio::test]
    async fn what_cannot_be_saved_is_refused_before_anything_runs() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("save-refused");
        let resolver = YtDlpResolver::new().with_program(scratch.yt_dlp("exit 0"));
        let options = ResolveOptions::default();
        let not_a_video: TrackId = "ytmusic:--exec=rm".parse().unwrap();
        assert!(matches!(
            resolver
                .download(&not_a_video, &target(&scratch), &options)
                .await,
            Err(ProviderError::NotFound(_))
        ));
        let nowhere = SaveTarget::new(scratch.0.join("missing"), "abc").unwrap();
        assert!(
            resolver
                .download(&track(), &nowhere, &options)
                .await
                .is_err()
        );
        assert_eq!(scratch.asked(), Vec::<String>::new());

        // And a yt-dlp that is not there is said to be missing.
        let error = resolver
            .with_program("/nonexistent/yt-dlp")
            .download(&track(), &target(&scratch), &options)
            .await
            .unwrap_err();
        assert!(
            error.to_string().starts_with("yt-dlp is missing"),
            "{error}"
        );
        assert_eq!(scratch.left_behind(), 0);
    }

    #[tokio::test]
    async fn a_stream_that_takes_too_long_to_find_is_given_up_with_all_it_started() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("resolve-hangs");
        std::fs::create_dir_all(scratch.private()).unwrap();
        let script = format!("cd '{}'\n{}", scratch.private().display(), hangs(&scratch));
        let resolver = YtDlpResolver::new()
            .with_program(scratch.yt_dlp(&script))
            .with_resolve_limit(Duration::from_secs(1));
        let (track, options) = (track(), ResolveOptions::default());
        let answer =
            tokio::time::timeout(Duration::from_secs(20), resolver.resolve(&track, &options));
        let error = answer.await.expect("it is given up").unwrap_err();
        assert_eq!(
            error,
            ProviderError::Network("yt-dlp took too long to find the song's audio".into())
        );
        assert!(are_gone(&scratch).await);
    }

    #[tokio::test]
    async fn the_wait_for_a_stream_to_be_given_out_is_not_yt_dlps_time() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("resolve-waits");
        let limit = Duration::from_secs(1);
        let at = SystemTime::now() + Duration::from_secs(3);
        // More than the pipe holds, and more than is kept of a save's
        // words: all of it is needed.
        let dump = serde_json::json!({
            "formats": "x".repeat(300 * 1024),
            "url": "https://example.googlevideo.com/a",
            "available_at": at.duration_since(UNIX_EPOCH).unwrap().as_secs_f64(),
        });
        let said = scratch.0.join("dump.json");
        std::fs::write(&said, dump.to_string()).unwrap();
        let stream = YtDlpResolver::new()
            .with_program(scratch.yt_dlp(&format!("cat '{}'", said.display())))
            .with_resolve_limit(limit)
            .resolve(&track(), &ResolveOptions::default())
            .await
            .unwrap();
        assert_eq!(stream.url, "https://example.googlevideo.com/a");
        assert!(SystemTime::now() >= at, "waited for past the limit");
    }

    #[tokio::test]
    async fn a_missing_program_is_a_clear_error() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let resolver = YtDlpResolver::new().with_program("/nonexistent/yt-dlp");
        let error = resolver
            .resolve(&track(), &ResolveOptions::default())
            .await
            .expect_err("fails");
        let said = error.to_string();
        assert!(said.starts_with("yt-dlp is missing"), "{said}");
        // The same words as the notice at start-up.
        assert!(said.ends_with(requirements::GET_YT_DLP), "{said}");
    }

    #[tokio::test]
    async fn a_missing_program_is_among_what_the_resolver_needs() {
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let resolver = YtDlpResolver::new().with_program("/nonexistent/yt-dlp");
        let needs = resolver.requirements().await;
        azmusic_provider::testkit::check_requirements(&needs);
        assert_eq!(needs[0].name, "yt-dlp");
        assert_eq!(needs[0].state, azmusic_provider::RequirementState::Missing);
        assert_eq!(needs[0].advice, requirements::GET_YT_DLP);
    }
}
