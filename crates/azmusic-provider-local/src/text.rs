// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How names are compared, and how ids are made.

use std::fmt::Write as _;

use icu_normalizer::DecomposingNormalizerBorrowed;
use sha2::{Digest, Sha256};

/// The longest text taken from a tag, in characters. Longer ones are a
/// broken file or a joke, and every list would have to lay them out.
const LONGEST: usize = 500;

/// `text` as a search compares it: without case, accents, the difference
/// between one space and several, or that between the quotes and dashes of
/// print and those of a keyboard.
pub(crate) fn fold(text: &str) -> String {
    // Most names, and looking each letter up is most of the work.
    if text.is_ascii() {
        return one_spaced(&text.to_ascii_lowercase());
    }
    let plain: String = DecomposingNormalizerBorrowed::new_nfkd()
        .normalize_iter(text.chars().flat_map(char::to_lowercase))
        // The accents of Latin, Greek and Cyrillic letters. Marks of other
        // scripts stay: there they make another letter.
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            '\u{2010}' | '–' | '—' => '-',
            _ => c,
        })
        .collect();
    one_spaced(&plain)
}

/// `text` as two files' tags are compared to tell whether they name the
/// same artist or album. Case, spacing and the two ways of writing an
/// accented letter do not count; the accent itself does.
pub(crate) fn same_name(text: &str) -> String {
    if text.is_ascii() {
        return one_spaced(&text.to_ascii_lowercase());
    }
    let plain: String = DecomposingNormalizerBorrowed::new_nfd()
        .normalize_iter(text.chars().flat_map(char::to_lowercase))
        .collect();
    one_spaced(&plain)
}

/// What a tag says, fit to be shown on one line. `None` when that is
/// nothing.
pub(crate) fn clean(text: &str) -> Option<String> {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LONGEST)
        .collect();
    Some(one_spaced(&line)).filter(|line| !line.is_empty())
}

fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An id worked out from `parts` alone, so that the same file or the same
/// name always has the same one. It is a digest: a path is never in an id,
/// and an id is never turned back into a path.
pub(crate) fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        // The length first, or two parts could be cut elsewhere and still
        // give the same id.
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    let mut id = String::with_capacity(32);
    for byte in &hash.finalize()[..16] {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_ignores_case_accents_and_spacing() {
        assert_eq!(fold("  Éclat   D'Été "), "eclat d'ete");
        // The same word with the accent as a letter of its own.
        assert_eq!(fold("E\u{301}clat"), fold("éclat"));
        assert_eq!(fold("ＦＵＬＬ width"), "full width");
        assert_eq!(fold(" FULL\t width "), "full width");
        // As good taggers write them, and as a keyboard does.
        assert_eq!(fold("Don’t “Go”"), fold("don't \"go\""));
        assert_eq!(fold("Jay‐Z – Live"), fold("jay-z - live"));
        // A mark that makes another letter is kept.
        assert_ne!(fold("が"), fold("か"));
    }

    #[test]
    fn names_differ_by_their_accents_but_not_by_how_they_are_written() {
        assert_eq!(same_name("Ze\u{301}phyr "), same_name("zéphyr"));
        assert_ne!(same_name("Zephyr"), same_name("Zéphyr"));
        assert_eq!(same_name("The  Kerbs"), "the kerbs");
    }

    #[test]
    fn a_tag_is_made_fit_for_one_line() {
        assert_eq!(clean(" One\n\0Two "), Some("One Two".into()));
        assert_eq!(clean(" \0 "), None);
        assert_eq!(
            clean(&"é".repeat(9000)).map(|t| t.chars().count()),
            Some(LONGEST)
        );
    }

    #[test]
    fn an_id_depends_on_where_its_parts_are_cut() {
        assert_eq!(digest(&[b"ab", b"c"]), digest(&[b"ab", b"c"]));
        assert_ne!(digest(&[b"ab", b"c"]), digest(&[b"a", b"bc"]));
        // Queues, lists and saved songs hold these.
        assert_eq!(digest(&[b"ab", b"c"]), "43ee655579de01ca739b3f95c1c2d3f4");
    }
}
