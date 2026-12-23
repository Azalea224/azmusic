// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the binary gathers for the diagnostics page: the log, kept as it
//! is written, and the folders azmusic uses.
//!
//! The log goes to two places. Standard error gets it as before; a second
//! layer puts the same lines into a [`LogBuffer`], which holds the last
//! couple of thousand for the interface to show. `AZMUSIC_LOG` filters
//! both alike.

use std::fmt::Write as _;
use std::path::PathBuf;

use azmusic_core::{LogBuffer, LogLevel, SettingsFile};
use azmusic_plugin_host::PluginDirs;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Starts logging, and returns where its recent lines are kept.
pub(crate) fn init_logging() -> LogBuffer {
    let kept = LogBuffer::default();
    let filter = EnvFilter::try_from_env("AZMUSIC_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(Keep(kept.clone()))
        .init();
    kept
}

/// Puts every logged line into a [`LogBuffer`].
struct Keep(LogBuffer);

impl<S: Subscriber> Layer<S> for Keep {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut line = Line::default();
        event.record(&mut line);
        let metadata = event.metadata();
        let level = match *metadata.level() {
            Level::ERROR => LogLevel::Error,
            Level::WARN => LogLevel::Warn,
            Level::INFO => LogLevel::Info,
            Level::DEBUG => LogLevel::Debug,
            Level::TRACE => LogLevel::Trace,
        };
        self.0.push(level, metadata.target(), &line.text());
    }
}

/// One event's message and fields, written the way the line on standard
/// error is: the message, then `name=value` for each field.
#[derive(Default)]
struct Line {
    message: String,
    fields: String,
}

impl Line {
    fn text(&self) -> String {
        if self.message.is_empty() {
            self.fields.trim_start().to_owned()
        } else {
            format!("{}{}", self.message, self.fields)
        }
    }
}

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // Writing to a string cannot fail.
        let _ = if field.name() == "message" {
            write!(self.message, "{value:?}")
        } else {
            write!(self.fields, " {}={value:?}", field.name())
        };
    }
}

/// The folders and files azmusic uses, each with what it is, for the
/// diagnostics page to list. Only places: nothing is read from them here.
pub(crate) fn places(
    settings: Option<&SettingsFile>,
    plugins: Option<&PluginDirs>,
) -> Vec<(String, PathBuf)> {
    let mut places = Vec::new();
    if let Some(settings) = settings {
        places.push(("Settings file".to_owned(), settings.path().to_path_buf()));
    }
    if let Some(dirs) = plugins {
        // Plugin storage is a folder of the state folder, where the
        // sign-in is also kept on a desktop with no keyring.
        if let Some(state) = dirs.state.parent() {
            places.push(("State folder".to_owned(), state.to_path_buf()));
        }
        places.push(("Your plugins folder".to_owned(), dirs.user.clone()));
        for shipped in dirs.bundled.iter().filter(|dir| dir.is_dir()) {
            places.push(("Shipped plugins folder".to_owned(), shipped.clone()));
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logged_line_is_kept_as_it_reads_on_standard_error() {
        let kept = LogBuffer::new(8);
        let subscriber = tracing_subscriber::registry().with(Keep(kept.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let track = "fake:t1";
            tracing::warn!(%track, tries = 2, why = "it was refused", "could not {}", "play");
            tracing::info!(count = 3);
            tracing::debug!("two\nlines");
        });
        let lines = kept.lines();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].level, LogLevel::Warn);
        assert_eq!(lines[0].source, module_path!());
        assert_eq!(
            lines[0].text,
            "could not play track=fake:t1 tries=2 why=\"it was refused\""
        );
        assert_eq!(lines[1].text, "count=3");
        assert_eq!(
            (lines[2].level, lines[2].text.as_str()),
            (LogLevel::Debug, "two lines")
        );
    }

    #[test]
    fn the_filter_decides_what_is_kept() {
        let kept = LogBuffer::new(8);
        let subscriber = tracing_subscriber::registry()
            .with(EnvFilter::new("warn"))
            .with(Keep(kept.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("not kept");
            tracing::error!("kept");
        });
        let texts: Vec<String> = kept.lines().into_iter().map(|line| line.text).collect();
        assert_eq!(texts, ["kept"]);
    }

    #[test]
    fn the_places_are_named() {
        let settings = SettingsFile::at("/home/someone/.config/azmusic/settings.toml");
        let dirs = PluginDirs {
            bundled: vec!["/nonexistent/lib/azmusic/plugins".into()],
            user: "/home/someone/.local/share/azmusic/plugins".into(),
            state: "/home/someone/.local/state/azmusic/plugins".into(),
        };
        let places = places(Some(&settings), Some(&dirs));
        let named: Vec<(&str, &str)> = places
            .iter()
            .map(|(name, place)| (name.as_str(), place.to_str().unwrap()))
            .collect();
        assert_eq!(
            named,
            [
                (
                    "Settings file",
                    "/home/someone/.config/azmusic/settings.toml"
                ),
                ("State folder", "/home/someone/.local/state/azmusic"),
                (
                    "Your plugins folder",
                    "/home/someone/.local/share/azmusic/plugins"
                ),
                // A folder of shipped plugins that is not there is left out.
            ]
        );
        assert!(super::places(None, None).is_empty());
    }
}
