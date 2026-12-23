// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the searches the service offers while one is being typed.
//!
//! The reply is a few sections of rows. A row that is a search to run
//! comes as a `searchSuggestionRenderer`, or as a
//! `historySuggestionRenderer` when it is one the account ran before; both
//! carry their text in pieces, the typed part marked `bold`. The rows of a
//! later section are songs, artists and the like, to open rather than to
//! search for: those are left out here.

use azmusic_model::{SearchSuggestion, SuggestionPart};
use azmusic_provider::{ProviderError, Result};
use serde_json::Value;

use crate::catalog::{reply_error, run_text};

/// Reads the reply to a partly typed search.
///
/// Fails only if the reply as a whole is not what such a reply looks like.
/// A row that cannot be read is skipped, and a search offered twice is
/// kept once.
pub(crate) fn parse_suggestions(reply: &str) -> Result<Vec<SearchSuggestion>> {
    let reply: Value = serde_json::from_str(reply).map_err(|_| {
        ProviderError::Incompatible("the reply to a search being typed was not JSON".into())
    })?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    // A reply with no sections is taken as nothing to offer.
    let rows = reply
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|section| section.pointer("/searchSuggestionsSectionRenderer/contents"))
        .filter_map(Value::as_array)
        .flatten();

    let mut found: Vec<SearchSuggestion> = Vec::new();
    let mut skipped = 0_usize;
    for row in rows {
        // Something to open, not a search.
        if row.get("musicResponsiveListItemRenderer").is_some() {
            continue;
        }
        let read = row
            .get("searchSuggestionRenderer")
            .or_else(|| row.get("historySuggestionRenderer"))
            .and_then(suggestion_from_row);
        match read {
            Some(suggestion) => {
                if !found.iter().any(|kept| kept.query == suggestion.query) {
                    found.push(suggestion);
                }
            }
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(
            skipped,
            kept = found.len(),
            "skipped unreadable suggestions"
        );
    }
    // Every row being unreadable means the layout changed.
    if found.is_empty() && skipped > 0 {
        return Err(ProviderError::Incompatible(
            "none of the search suggestions could be read".into(),
        ));
    }
    Ok(found)
}

/// One row as a search to offer. `None` if it has neither a search to run
/// nor text to show.
fn suggestion_from_row(row: &Value) -> Option<SearchSuggestion> {
    let parts: Vec<SuggestionPart> = row
        .pointer("/suggestion/runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|run| {
            let text = run_text(run).filter(|text| !text.is_empty())?;
            Some(SuggestionPart {
                text: text.to_owned(),
                typed: run.get("bold").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    let shown: String = parts.iter().map(|part| part.text.as_str()).collect();
    let shown = shown.trim();
    // A row normally says which search it runs. One that does not still
    // shows the words to search for.
    let query = row
        .pointer("/navigationEndpoint/searchEndpoint/query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .or_else(|| Some(shown).filter(|shown| !shown.is_empty()))?
        .to_owned();
    let parts = if shown.is_empty() {
        vec![SuggestionPart {
            text: query.clone(),
            typed: false,
        }]
    } else {
        parts
    };
    Some(SearchSuggestion { query, parts })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Trimmed from a real reply to `daft pu`, asked signed out.
    const RECORDED: &str = include_str!("fixtures/suggestions.json");

    /// A suggestion as text, with what was typed in brackets.
    fn shown(suggestion: &SearchSuggestion) -> String {
        suggestion
            .parts
            .iter()
            .map(|part| match part.typed {
                true => format!("[{}]", part.text),
                false => part.text.clone(),
            })
            .collect()
    }

    /// A row of the shape both kinds of text suggestion have.
    fn row(kind: &str, typed: &str, rest: &str) -> Value {
        json!({ kind: {
            "suggestion": { "runs": [{ "text": typed, "bold": true }, { "text": rest }] },
            "navigationEndpoint": { "searchEndpoint": { "query": format!("{typed}{rest}") } },
        }})
    }

    fn reply_of(rows: Vec<Value>) -> String {
        json!({ "contents": [{ "searchSuggestionsSectionRenderer": { "contents": rows } }] })
            .to_string()
    }

    #[test]
    fn reads_a_recorded_reply() {
        let found = parse_suggestions(RECORDED).unwrap();
        let queries: Vec<&str> = found.iter().map(|s| s.query.as_str()).collect();
        // The artist and the video in the second section are not searches.
        assert_eq!(
            queries,
            [
                "daft punk",
                "daft punk veridis quo",
                "lose yourself to dance daft punk",
                "one more time daft punk",
            ]
        );
        let texts: Vec<String> = found.iter().map(shown).collect();
        assert_eq!(
            texts,
            [
                "[daft pu]nk",
                "[daft pu]nk veridis quo",
                "lose yourself to dance [daft pu]nk",
                "one more time [daft pu]nk",
            ]
        );
        for suggestion in &found {
            assert_eq!(suggestion.text(), suggestion.query);
        }
    }

    #[test]
    fn reads_searches_the_account_ran_before_alongside_the_rest() {
        // Hand-built: no reply to a signed-in request has been recorded.
        let reply = reply_of(vec![
            row("historySuggestionRenderer", "lan", "terns live"),
            row("searchSuggestionRenderer", "lan", "tern song"),
            // Offered both as history and as a suggestion: kept once.
            row("searchSuggestionRenderer", "lan", "terns live"),
        ]);
        let texts: Vec<String> = parse_suggestions(&reply)
            .unwrap()
            .iter()
            .map(shown)
            .collect();
        assert_eq!(texts, ["[lan]terns live", "[lan]tern song"]);
    }

    #[test]
    fn a_row_that_cannot_be_read_is_skipped() {
        let reply = reply_of(vec![
            json!({ "searchSuggestionRenderer": { "icon": { "iconType": "SEARCH" } } }),
            json!({ "somethingNewRenderer": {} }),
            json!("not a row at all"),
            row("searchSuggestionRenderer", "lan", "terns"),
        ]);
        let found = parse_suggestions(&reply).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].query, "lanterns");
    }

    #[test]
    fn a_row_with_half_of_what_it_should_have_is_still_a_search() {
        let reply = reply_of(vec![
            // No search named: the words shown are what to search for.
            json!({ "searchSuggestionRenderer": {
                "suggestion": { "runs": [{ "text": "low ", "bold": true }, { "text": "tide " }] },
            }}),
            // Nothing to show: the search itself is shown.
            json!({ "searchSuggestionRenderer": {
                "navigationEndpoint": { "searchEndpoint": { "query": "paper lanterns" } },
            }}),
        ]);
        let found = parse_suggestions(&reply).unwrap();
        assert_eq!(found[0].query, "low tide");
        assert_eq!(shown(&found[0]), "[low ]tide ");
        assert_eq!(found[1].query, "paper lanterns");
        assert_eq!(shown(&found[1]), "paper lanterns");
    }

    #[test]
    fn a_reply_with_nothing_to_offer_is_not_an_error() {
        assert_eq!(parse_suggestions("{}").unwrap(), []);
        assert_eq!(parse_suggestions(r#"{"contents": []}"#).unwrap(), []);
        // Only things to open.
        let reply = reply_of(vec![json!({ "musicResponsiveListItemRenderer": {} })]);
        assert_eq!(parse_suggestions(&reply).unwrap(), []);
    }

    #[test]
    fn a_reply_that_is_not_one_says_so() {
        assert!(matches!(
            parse_suggestions("<html>"),
            Err(ProviderError::Incompatible(_))
        ));
        // Rows, and not one of them readable: the layout has changed.
        let reply = reply_of(vec![json!({ "searchSuggestionRenderer": {} })]);
        assert!(matches!(
            parse_suggestions(&reply),
            Err(ProviderError::Incompatible(_))
        ));
        let refused = r#"{"error": {"code": 429, "message": "slow down"}}"#;
        assert!(matches!(
            parse_suggestions(refused),
            Err(ProviderError::RateLimited)
        ));
    }
}
