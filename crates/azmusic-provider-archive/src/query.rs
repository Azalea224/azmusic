// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the archive's search is asked.
//!
//! The archive holds far more than this source is for, so a query can only
//! be made for a [`Part`], and every one of those begins with the
//! collections it is confined to. What the user typed goes in as quoted
//! words with nothing left in them that means something to the search
//! engine, or it could close the brackets and ask for everything.

/// How much of what was typed is searched for.
const MOST_WORDS: usize = 12;
const LONGEST_WORD: usize = 60;

/// The part of the archive a query looks in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The bands of the Live Music Archive: collections inside it.
    Bands,
    /// Its concerts.
    Concerts,
    /// The releases of the netlabels.
    Releases,
    /// Concerts and releases alike.
    Everything,
}

impl Part {
    pub(crate) fn confines(self) -> &'static str {
        match self {
            Self::Bands => "collection:(etree) AND mediatype:(collection)",
            Self::Concerts => "collection:(etree) AND mediatype:(etree OR audio)",
            Self::Releases => "collection:(netlabels) AND mediatype:(etree OR audio)",
            Self::Everything => "collection:(etree OR netlabels) AND mediatype:(etree OR audio)",
        }
    }
}

/// The order results come in.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Order {
    /// The most often fetched first, ever or in the last week.
    Popular,
    PopularThisWeek,
    /// The last to arrive at the archive first.
    Added,
    /// The last to be played or released first.
    Newest,
}

/// One query, and how much of its answer is wanted.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    text: String,
    order: Order,
    rows: u16,
}

impl Query {
    pub(crate) fn all(part: Part, order: Order, rows: u16) -> Self {
        Self {
            text: part.confines().to_owned(),
            order,
            rows,
        }
    }

    /// Every word has to be in the title, the maker's name or the
    /// subjects. `None` when nothing that was typed is a word.
    pub(crate) fn words(part: Part, typed: &str, rows: u16) -> Option<Self> {
        let words = words(typed);
        if words.is_empty() {
            return None;
        }
        let mut query = Self::all(part, Order::Popular, rows);
        for word in words {
            query.text.push_str(&format!(
                " AND (title:\"{word}\" OR creator:\"{word}\" OR subject:\"{word}\")"
            ));
        }
        Some(query)
    }

    /// A band's concerts. `band` has passed
    /// [`is_identifier`](crate::items::is_identifier), which leaves nothing
    /// in it that could end the quotes.
    pub(crate) fn concerts_of(band: &str, order: Order, rows: u16) -> Self {
        let mut query = Self::all(Part::Concerts, order, rows);
        query.text.push_str(&format!(" AND collection:\"{band}\""));
        query
    }

    /// The query as the pairs of an address.
    pub(crate) fn pairs(&self) -> Vec<(&'static str, String)> {
        let sort = match self.order {
            Order::Popular => "downloads desc",
            Order::PopularThisWeek => "week desc",
            Order::Added => "publicdate desc",
            Order::Newest => "date desc",
        };
        let mut pairs = vec![("q", self.text.clone())];
        // Not `collection`: it also names everyone who marked an item as a
        // favourite, which is nobody's business here and most of the bytes.
        pairs.extend(
            [
                "identifier",
                "title",
                "creator",
                "mediatype",
                "year",
                "date",
            ]
            .map(|field| ("fl[]", field.to_owned())),
        );
        pairs.extend([
            ("sort[]", sort.to_owned()),
            ("rows", self.rows.to_string()),
            ("page", "1".to_owned()),
            ("output", "json".to_owned()),
        ]);
        pairs
    }
}

/// The words of a text: letters and digits, with the marks inside them
/// that make one word of `1977-05-08` or `don't`. In lower case, since the
/// engine takes `OR` and `NOT` for its own only in capitals.
fn words(typed: &str) -> Vec<String> {
    typed
        .split_whitespace()
        .filter_map(|word| {
            let kept: String = word
                .chars()
                .map(|c| if c == '\u{2019}' { '\'' } else { c })
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '\'' | '&' | '/'))
                .take(LONGEST_WORD)
                .flat_map(char::to_lowercase)
                .collect();
            let word = kept.trim_matches(|c: char| !c.is_alphanumeric());
            (!word.is_empty()).then(|| word.to_owned())
        })
        .take(MOST_WORDS)
        .collect()
}

/// The collections nothing is ever listed from outside of, for the tests.
#[cfg(test)]
pub(crate) fn is_confined(query: &str) -> bool {
    [
        Part::Bands,
        Part::Concerts,
        Part::Releases,
        Part::Everything,
    ]
    .iter()
    .any(|part| {
        query.strip_prefix(part.confines()).is_some_and(|rest| {
            // Whatever follows only narrows it: outside quotes and one
            // pair of brackets there is nothing but AND.
            let mut depth = 0;
            let mut quoted = false;
            let mut outside = String::new();
            for c in rest.chars() {
                match c {
                    '"' => quoted = !quoted,
                    _ if quoted => {}
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ if depth == 0 => outside.push(c),
                    _ => {}
                }
                if depth < 0 {
                    return false;
                }
            }
            !quoted
                && depth == 0
                && outside
                    .split_whitespace()
                    .all(|word| word == "AND" || word == "collection:")
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_becomes_plain_words() {
        for (typed, wanted) in [
            ("Dark  Star", vec!["dark", "star"]),
            (
                "1977-05-08 Barton Hall",
                vec!["1977-05-08", "barton", "hall"],
            ),
            ("don't -- (NOT) \"a\"", vec!["don't", "not", "a"]),
            ("Żółć 東京", vec!["żółć", "東京"]),
            ("title:x\\", vec!["titlex"]),
            (" *?~^ ", vec![]),
        ] {
            assert_eq!(words(typed), wanted, "{typed}");
        }
        assert_eq!(words(&"a ".repeat(400)).len(), MOST_WORDS);
        assert_eq!(words(&"a".repeat(4000))[0].len(), LONGEST_WORD);
    }

    #[test]
    fn nothing_that_is_typed_leads_out_of_the_collections() {
        for typed in [
            "a",
            ") OR (collection:movies",
            "\") OR mediatype:(movies) OR (title:\"",
            "x\" OR \"y",
            "a\\\" OR b",
            "/.*/ OR *:*",
            "[* TO *]",
        ] {
            for part in [Part::Bands, Part::Concerts, Part::Releases] {
                let query = Query::words(part, typed, 5).expect("there are words in it");
                assert!(is_confined(&query.text), "{typed}: {}", query.text);
                assert_eq!(
                    query.text.matches('"').count() % 6,
                    0,
                    "a word is quoted three times over: {}",
                    query.text
                );
            }
        }
        assert!(Query::words(Part::Concerts, " () ", 5).is_none());
        // The check itself can fail.
        assert!(!is_confined("collection:(movies)"));
        assert!(!is_confined(&format!(
            "{} OR (x)",
            Part::Concerts.confines()
        )));
        assert!(is_confined(
            &Query::concerts_of("GratefulDead", Order::Newest, 5).text
        ));
    }
}
