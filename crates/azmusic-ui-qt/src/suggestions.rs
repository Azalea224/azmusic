// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The searches offered under the search field while one is typed.
//!
//! [`qobject::Suggestions`] asks the core and keeps the answer for QML as
//! JSON text, next to the typed text the answer is for.
//! `SearchSuggestions.qml` decides when to ask and draws the rows.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_model::SearchSuggestion;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};

use crate::context;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// What the service offers for a partly typed search. QML reaches
        /// it as the singleton `Suggestions`.
        ///
        /// `rows` is JSON text: an array with, for each search offered,
        /// `query` (the search to run), `text` (what is shown, whole) and
        /// `parts` (the same in pieces, each with its `text` and whether
        /// it is what was `typed`). `prefix` is the typed text that
        /// `rows` answers. The two change together, so QML can show the
        /// rows only while the field still holds `prefix`.
        #[qobject]
        #[qml_element = "Suggestions"]
        #[qml_singleton]
        #[qproperty(QString, prefix)]
        #[qproperty(QString, rows)]
        type Suggestions = super::SuggestionsRust;

        /// Asks what the service offers for `text`, as it was typed. The
        /// answer replaces `rows` and `prefix`, unless something else was
        /// asked in the meantime. A failure counts as nothing offered:
        /// the user asked for nothing, so nothing is said.
        #[qinvokable]
        fn ask(self: Pin<&mut Suggestions>, text: &QString);
    }

    impl cxx_qt::Threading for Suggestions {}
}

/// How many searches are shown at most, so that the list stays a list to
/// glance at whatever a service sends.
const SHOWN: usize = 8;

/// Backing data for [`qobject::Suggestions`].
#[derive(Debug)]
pub struct SuggestionsRust {
    prefix: QString,
    rows: QString,
    /// Counts the times the service was asked, so a slow answer to an
    /// earlier text cannot replace the answer to a later one.
    generation: u64,
}

impl Default for SuggestionsRust {
    fn default() -> Self {
        Self {
            prefix: QString::default(),
            rows: QString::from("[]"),
            generation: 0,
        }
    }
}

impl qobject::Suggestions {
    /// Asks the core. See the bridge declaration.
    pub fn ask(mut self: Pin<&mut Self>, text: &QString) {
        let generation = self.generation + 1;
        self.as_mut().rust_mut().generation = generation;
        let Some(context) = context::get() else {
            return;
        };
        let typed = text.to_string();
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let answer = context
                .app
                .search_suggestions(&context.provider, &typed)
                .await;
            // The closure runs on the Qt thread. Queuing fails only if the
            // object is gone, in which case there is nobody to tell.
            let _ = qt_thread.queue(move |mut suggestions| {
                if suggestions.generation != generation {
                    return;
                }
                let found = answer.unwrap_or_else(|error| {
                    tracing::debug!(%error, "no search suggestions");
                    Vec::new()
                });
                // The rows first: there is then no moment at which the new
                // text stands next to the rows for the old one.
                suggestions
                    .as_mut()
                    .set_rows(QString::from(rows_json(&found)));
                suggestions.as_mut().set_prefix(QString::from(typed));
            });
        });
    }
}

/// The searches offered, as the JSON text QML draws from.
fn rows_json(found: &[SearchSuggestion]) -> String {
    let rows = found.iter().take(SHOWN).map(|suggestion| {
        let parts: Vec<Value> = suggestion
            .parts
            .iter()
            .map(|part| json!({ "text": piece(&part.text), "typed": part.typed }))
            .collect();
        json!({
            "query": suggestion.query,
            "text": one_line(&suggestion.text()),
            "parts": parts,
        })
    });
    Value::Array(rows.collect()).to_string()
}

/// Text for a row that is one line high: a line break or a tab from the
/// service becomes a space.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// One piece of a row's text. The pieces are drawn side by side, each as
/// wide as its text, and Qt leaves the spaces at the end of a text out of
/// its width; so those are made spaces that count, or "paper " and
/// "lanterns" would be drawn as one word.
fn piece(text: &str) -> String {
    let text = one_line(text);
    let kept = text.trim_end_matches(' ');
    let spaces = text.len() - kept.len();
    format!("{kept}{}", "\u{a0}".repeat(spaces))
}

#[cfg(test)]
mod tests {
    use azmusic_model::SuggestionPart;

    use super::*;

    #[test]
    fn rows_hold_the_search_and_its_text_in_pieces() {
        let found = [
            SearchSuggestion::marking("Paper Lanterns", "lan"),
            SearchSuggestion::marking("Lantern Song", "lan"),
        ];
        let rows: Value = serde_json::from_str(&rows_json(&found)).expect("it is JSON");
        assert_eq!(
            rows,
            json!([
                {
                    "query": "Paper Lanterns",
                    "text": "Paper Lanterns",
                    "parts": [
                        // The space is one that keeps its width.
                        { "text": "Paper\u{a0}", "typed": false },
                        { "text": "Lan", "typed": true },
                        { "text": "terns", "typed": false },
                    ],
                },
                {
                    "query": "Lantern Song",
                    "text": "Lantern Song",
                    "parts": [
                        { "text": "Lan", "typed": true },
                        { "text": "tern Song", "typed": false },
                    ],
                },
            ])
        );
        assert_eq!(rows_json(&[]), "[]");
    }

    #[test]
    fn a_row_is_one_line_whatever_the_service_sends() {
        let odd = SearchSuggestion {
            query: "low tide".into(),
            parts: vec![SuggestionPart {
                text: "low\ntide\t".into(),
                typed: false,
            }],
        };
        let rows: Value = serde_json::from_str(&rows_json(&[odd])).expect("it is JSON");
        assert_eq!(rows[0]["text"], "low tide ");
        assert_eq!(rows[0]["parts"][0]["text"], "low tide\u{a0}");
        // The search itself is run as the service gave it.
        assert_eq!(rows[0]["query"], "low tide");
    }

    #[test]
    fn a_long_answer_is_cut_to_a_list_to_glance_at() {
        let many: Vec<SearchSuggestion> = (0..20)
            .map(|n| SearchSuggestion::marking(format!("lantern {n}"), "lan"))
            .collect();
        let rows: Value = serde_json::from_str(&rows_json(&many)).expect("it is JSON");
        assert_eq!(rows.as_array().map(Vec::len), Some(SHOWN));
        assert_eq!(rows[SHOWN - 1]["query"], format!("lantern {}", SHOWN - 1));
    }
}
