// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Words out of a feed, made fit to show, and how ids are made.
//!
//! What a feed says is markup as often as not. Nothing of it is ever
//! interpreted: the tags are taken out and what is left is plain text of a
//! sane length.

use icu_normalizer::DecomposingNormalizerBorrowed;
use sha2::{Digest, Sha256};

/// Tags that end a line of the text they stand in.
const LINE_TAGS: [&str; 15] = [
    "p",
    "br",
    "div",
    "li",
    "ul",
    "ol",
    "tr",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
];

/// Tags whose content is not words.
const SILENT_TAGS: [&str; 2] = ["script", "style"];

/// The named references that turn up in feeds. XML knows the first five
/// only, but feeds use the rest all the same.
const NAMED: [(&str, char); 58] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", ' '),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("hellip", '\u{2026}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201a}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("bdquo", '\u{201e}'),
    ("laquo", '«'),
    ("raquo", '»'),
    ("bull", '\u{2022}'),
    ("middot", '·'),
    ("copy", '©'),
    ("reg", '®'),
    ("trade", '\u{2122}'),
    ("euro", '€'),
    ("pound", '£'),
    ("deg", '°'),
    ("sect", '§'),
    ("times", '×'),
    ("iexcl", '¡'),
    ("iquest", '¿'),
    ("szlig", 'ß'),
    ("agrave", 'à'),
    ("aacute", 'á'),
    ("acirc", 'â'),
    ("atilde", 'ã'),
    ("auml", 'ä'),
    ("aring", 'å'),
    ("aelig", 'æ'),
    ("ccedil", 'ç'),
    ("egrave", 'è'),
    ("eacute", 'é'),
    ("ecirc", 'ê'),
    ("euml", 'ë'),
    ("iacute", 'í'),
    ("icirc", 'î'),
    ("iuml", 'ï'),
    ("ntilde", 'ñ'),
    ("oacute", 'ó'),
    ("ocirc", 'ô'),
    ("otilde", 'õ'),
    ("ouml", 'ö'),
    ("oslash", 'ø'),
    ("uacute", 'ú'),
    ("ucirc", 'û'),
    ("uuml", 'ü'),
    ("Auml", 'Ä'),
    ("Eacute", 'É'),
    ("Ouml", 'Ö'),
    ("Uuml", 'Ü'),
];

/// The longest reference looked for between a `&` and its `;`.
const LONGEST_REFERENCE: usize = 10;

/// What a reference stands for: `name` is what is between the `&` and the
/// `;`. `None` for one nobody knows, one a document declared itself
/// included: those are never looked up.
pub(crate) fn reference(name: &str) -> Option<char> {
    let Some(number) = name.strip_prefix('#') else {
        return NAMED
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, stands_for)| *stands_for);
    };
    let number = match number.strip_prefix(['x', 'X']) {
        Some(digits) => u32::from_str_radix(digits, 16),
        None => number.parse(),
    };
    // Windows' own numbers for quotes and dashes, which pages written
    // there used for years.
    let number = match number.ok()? {
        0x85 => 0x2026,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201c,
        0x94 => 0x201d,
        0x96 => 0x2013,
        0x97 => 0x2014,
        number => number,
    };
    char::from_u32(number)
}

/// `raw` with its references replaced. One that is not known, or a `&`
/// that begins none, stays as it is written.
pub(crate) fn unescape(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest
            .bytes()
            .take(LONGEST_REFERENCE + 2)
            .position(|byte| byte == b';')
            .and_then(|end| Some((reference(&rest[1..end])?, end + 1)));
        let (letter, length) = known.unwrap_or(('&', 1));
        text.push(letter);
        rest = &rest[length..];
    }
    text.push_str(rest);
    text
}

/// Whether a character is one to show. Those that are not would break a
/// line, or turn round the direction of words that are not the feed's.
fn is_shown(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2028}' | '\u{2029}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
        )
}

/// What `html` says, as plain text of at most `most` characters. A line
/// is one of the text's, not of the markup's, and none is empty. Empty
/// when it says nothing.
pub(crate) fn plain(html: &str, most: usize) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        words(&rest[..start], &mut text);
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let next = rest[1..].chars().next();
        if !next.is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            // No tag: `3 < 4`, `<3`.
            text.push('<');
            rest = &rest[1..];
            continue;
        }
        // One without an end was cut off, and so is what it would hide.
        let Some(end) = rest.find('>') else {
            rest = "";
            break;
        };
        let name = rest[1..end].trim_start_matches('/');
        let name = name
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map_or(name, |end| &name[..end])
            .to_ascii_lowercase();
        let opens = !rest.starts_with("</");
        rest = &rest[end + 1..];
        if LINE_TAGS.contains(&name.as_str()) {
            text.push('\n');
        } else if opens && SILENT_TAGS.contains(&name.as_str()) {
            rest = after_element(rest, &name);
        }
    }
    words(rest, &mut text);

    let mut shown = String::new();
    let mut left = most;
    for line in text.split('\n') {
        let line = one_spaced(line);
        if line.is_empty() || left == 0 {
            continue;
        }
        if !shown.is_empty() {
            shown.push('\n');
        }
        let cut: String = line.chars().take(left).collect();
        left -= cut.chars().count();
        shown.push_str(cut.trim_end());
    }
    shown
}

/// The same on one line, for a title or a name.
pub(crate) fn line(html: &str, most: usize) -> String {
    let text = plain(html, most).replace('\n', " ");
    if !text.is_empty() {
        return text;
    }
    // A title such as `<Untitled>` is all tag and yet means what it says.
    let raw: String = unescape(html).chars().filter(|c| is_shown(*c)).collect();
    one_spaced(&raw).chars().take(most).collect()
}

/// Adds words that stand between two tags. A line break in the markup is
/// a space, as a browser has it.
fn words(raw: &str, text: &mut String) {
    text.extend(unescape(raw).chars().filter_map(|c| match c {
        '\n' | '\r' | '\t' => Some(' '),
        c => is_shown(c).then_some(c),
    }));
}

/// What follows the end of the element `name`, which was just opened.
fn after_element<'a>(html: &'a str, name: &str) -> &'a str {
    let mut rest = html;
    while let Some(start) = rest.find("</") {
        rest = &rest[start + 2..];
        let ends = rest
            .get(..name.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(name));
        if ends {
            return rest.find('>').map_or("", |end| &rest[end + 1..]);
        }
    }
    ""
}

fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` as a search compares it: without case, accents, the difference
/// between one space and several, or that between the quotes and dashes of
/// print and those of a keyboard.
pub(crate) fn fold(text: &str) -> String {
    let plain: String = DecomposingNormalizerBorrowed::new_nfkd()
        .normalize_iter(text.chars().flat_map(char::to_lowercase))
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

/// An id worked out from `parts` alone, so that the same show and the same
/// episode always have the same one. It is a digest: no address can be
/// read out of it.
pub(crate) fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        // The length first, or two parts could be cut elsewhere and still
        // give the same id.
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `text` could have come from [`digest`]. Nothing else is ever
/// part of a file's name.
pub(crate) fn is_digest(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_taken_out_and_never_shown() {
        let html = "<p>Two <b>keepers</b> &amp; one\n lamp.</p><ul><li>Oil</li><li>Wick</li></ul>\
                    <!-- not <p>said</p> --><script>alert('no')</script>\
                    <img src=\"http://lamp.example/pixel.gif\"><a href='x'>More</a>";
        assert_eq!(plain(html, 500), "Two keepers & one lamp.\nOil\nWick\nMore");
    }

    #[test]
    fn a_sign_that_is_no_tag_stays() {
        assert_eq!(
            plain("3 < 4 > 2, I <3 AT&T & co", 99),
            "3 < 4 > 2, I <3 AT&T & co"
        );
        assert_eq!(line("<Untitled>", 99), "<Untitled>");
        // Escaped markup is words about markup.
        assert_eq!(plain("use &lt;b&gt;", 99), "use <b>");
    }

    #[test]
    fn what_is_cut_off_hides_nothing_and_ends() {
        assert_eq!(plain("Before <a href=\"http://x.example", 99), "Before");
        assert_eq!(plain("Before <!-- never ended", 99), "Before");
        assert_eq!(plain("Before <style>p {}", 99), "Before");
        // Letters of several bytes where a tag's name is looked for.
        assert_eq!(plain("<style>é</é</style>Ü", 99), "Ü");
    }

    #[test]
    fn control_characters_and_turned_directions_are_dropped() {
        assert_eq!(
            line("Lamp\u{0}\u{202e} oil\u{feff}\u{7}\r\nlit", 99),
            "Lamp oil lit"
        );
        assert_eq!(line("Lamp&#0;&#x202e;light", 99), "Lamplight");
    }

    #[test]
    fn a_text_is_cut_to_whole_characters() {
        assert_eq!(plain(&"é".repeat(9000), 40).chars().count(), 40);
        assert_eq!(plain("one<br>two<br>three", 6), "one\ntwo");
        assert_eq!(line("", 5), "");
    }

    #[test]
    fn references_are_resolved_once_and_from_the_table_alone() {
        assert_eq!(unescape("&amp;lt; &#233; &#xe9; &eacute;"), "&lt; é é é");
        assert_eq!(
            unescape("a=1&b=2&copyright;&lol9;&"),
            "a=1&b=2&copyright;&lol9;&"
        );
        assert_eq!(unescape("it&#146;s"), "it\u{2019}s");
        assert_eq!(unescape("&#xd800;&#99999999999;"), "&#xd800;&#99999999999;");
    }

    #[test]
    fn a_search_ignores_case_accents_and_spacing() {
        assert_eq!(fold("  Éclat   D'Été "), "eclat d'ete");
        // As websites print them, and as a keyboard has them.
        assert_eq!(fold("Don’t “Go” – Part‐2"), "don't \"go\" - part-2");
    }

    #[test]
    fn an_id_is_short_and_plain() {
        let id = digest(&["ab", "c"]);
        assert!(is_digest(&id), "{id}");
        assert_ne!(id, digest(&["a", "bc"]));
        for other in ["", "../../etc/passwd", "ABCDEFABCDEFABCDEFABCDEFABCDEFAB"] {
            assert!(!is_digest(other), "{other}");
        }
    }
}
