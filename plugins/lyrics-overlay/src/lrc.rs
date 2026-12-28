// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading synced lyrics in the LRC format: lines of text, each with the
//! time it is sung at, as in `[01:12.50] And so it goes`.
//!
//! Some files also say who wrote and played the song, in lines made to
//! look like lyrics; [`without_credits`] takes those out.

/// One line of lyrics and when it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    /// Milliseconds from the start of the track.
    pub(crate) at_ms: u64,
    /// The words. Empty for a pause in the singing.
    pub(crate) text: String,
}

/// Reads LRC text into lines, in the order they are sung.
///
/// A line may carry several times (`[00:10.00][01:10.00] Chorus`) and is
/// then repeated at each. Lines without a time, such as `[ar: Artist]`, are
/// left out, except `[offset: ms]`, which moves every line: a positive
/// offset makes the lyrics come sooner. The times some files give to each
/// word are taken out of the words. A line that cannot be read is skipped.
pub(crate) fn parse(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut offset_ms: i64 = 0;
    // Some files open with a byte order mark, which is not a space.
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some((tag, after)) = leading_tag(rest) {
            if let Some(at_ms) = time_of(tag) {
                times.push(at_ms);
            } else if let Some(offset) = offset_of(tag) {
                offset_ms = offset;
            } else if !times.is_empty() {
                // A bracket after the times is part of the words.
                break;
            }
            rest = after.trim_start();
        }
        if times.is_empty() {
            continue;
        }
        let words = without_word_times(rest);
        for at_ms in times {
            lines.push(Line {
                at_ms,
                text: words.clone(),
            });
        }
    }
    for line in &mut lines {
        // `saturating_neg`: the most negative offset has no opposite.
        line.at_ms = line.at_ms.saturating_add_signed(offset_ms.saturating_neg());
    }
    lines.sort_by_key(|line| line.at_ms);
    lines
}

/// The words of a line without the times that say when each is sung, as in
/// `<00:12.00> And <00:12.40> so`. Any other bracket is part of the words.
fn without_word_times(line: &str) -> String {
    let mut words = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(['<', '[']) {
        let (before, tag) = rest.split_at(at);
        words.push_str(before);
        let close = if tag.starts_with('<') { '>' } else { ']' };
        match tag[1..].split_once(close) {
            Some((time, after)) if time_of(time).is_some() => {
                // The spaces on either side of it are one.
                let spaced = words.is_empty() || words.ends_with(' ');
                rest = if spaced { after.trim_start() } else { after };
            }
            _ => {
                words.push_str(&tag[..1]);
                rest = &tag[1..];
            }
        }
    }
    words.push_str(rest);
    words.truncate(words.trim_end().len());
    words
}

/// The line being sung at `position_ms`: the last one that has started.
/// `None` before the first line.
pub(crate) fn line_at(lines: &[Line], position_ms: u64) -> Option<usize> {
    lines
        .partition_point(|line| line.at_ms <= position_ms)
        .checked_sub(1)
}

/// Takes out the credits a file opens and closes with: lines such as
/// `作词 : Somebody` or `Bass Guitar : Somebody`, given times like any
/// other so that players without a place for them show them anyway. Sung
/// along with the song they would be the first and the last "lines".
///
/// Only the run of them at either end goes, with the gaps beside it. A
/// line in the middle of the song stays whatever it looks like.
pub(crate) fn without_credits(mut lines: Vec<Line>) -> Vec<Line> {
    let closing = credit_run(lines.iter().rev());
    lines.truncate(lines.len() - closing);
    let opening = credit_run(lines.iter());
    lines.drain(..opening);
    lines
}

/// How many of the first `lines` are credits and the gaps around them.
/// Nothing unless a credit is among them: a gap alone is a pause.
fn credit_run<'a>(lines: impl Iterator<Item = &'a Line>) -> usize {
    let (mut seen, mut run) = (0, 0);
    for line in lines {
        if is_credit(&line.text) {
            seen += 1;
            run = seen;
        } else if line.text.is_empty() {
            seen += 1;
            if run > 0 {
                run = seen;
            }
        } else {
            break;
        }
    }
    run
}

/// Whether a line names somebody's part in the song: a few words, a colon
/// set off by spaces or a full-width one, and a name. A colon written the
/// ordinary way, as in `She said: stay`, is part of the words.
fn is_credit(text: &str) -> bool {
    let Some((part, name)) = text.split_once(" : ").or_else(|| text.split_once('：')) else {
        return false;
    };
    let part = part.trim();
    // "男：", "女：" and "合：" say who sings the line of a duet: he, she,
    // both. Every line of one may open so.
    let singers = part.chars().all(|c| matches!(c, '男' | '女' | '合'));
    !singers && part.chars().count() <= 40 && !name.trim().is_empty()
}

/// Splits `[tag]rest` into the tag's contents and the rest.
fn leading_tag(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('[')?.split_once(']')
}

/// Reads `mm:ss`, `mm:ss.x`, `mm:ss.xx` or `mm:ss.xxx` (some files write
/// `mm:ss:xx`) as milliseconds.
fn time_of(tag: &str) -> Option<u64> {
    let (minutes, rest) = tag.trim().split_once(':')?;
    let (seconds, fraction) = match rest.split_once(['.', ':']) {
        Some((seconds, fraction)) => (seconds, fraction),
        None => (rest, ""),
    };
    let minutes = digits(minutes, 4)?;
    let seconds = digits(seconds, 2)?;
    let fraction_ms = match fraction.len() {
        0 => 0,
        1 => digits(fraction, 1)? * 100,
        2 => digits(fraction, 2)? * 10,
        3 => digits(fraction, 3)?,
        _ => return None,
    };
    (seconds < 60).then_some(minutes * 60_000 + seconds * 1000 + fraction_ms)
}

/// Reads `offset: +250` or `offset:-250` as milliseconds.
fn offset_of(tag: &str) -> Option<i64> {
    let (name, value) = tag.split_once(':')?;
    if !name.trim().eq_ignore_ascii_case("offset") {
        return None;
    }
    value.trim().parse().ok()
}

/// Reads one to `most` ASCII digits as a number. `parse` alone would also
/// take a sign.
fn digits(text: &str, most: usize) -> Option<u64> {
    let fine = (1..=most).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    if fine { text.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(u64, &'static str)> {
        // Leaked so the test can compare plain tuples.
        parse(text)
            .into_iter()
            .map(|line| (line.at_ms, &*line.text.leak()))
            .collect()
    }

    #[test]
    fn reads_timed_lines() {
        let text =
            "[00:12.50] First line\n[00:17.2]Second line\n[01:02.345] Third\n[02:00] Fourth\n";
        assert_eq!(
            read(text),
            [
                (12_500, "First line"),
                (17_200, "Second line"),
                (62_345, "Third"),
                (120_000, "Fourth"),
            ]
        );
    }

    #[test]
    fn skips_what_has_no_time() {
        let text = "[ar: Somebody]\n[ti:A song]\n[length: 03:20]\n\nloose words\n[00:01.00] Sung\n[xx:yy] no\n[00:75.00] no\n[-1:02.00] no\n";
        assert_eq!(read(text), [(1000, "Sung")]);
    }

    #[test]
    fn repeats_a_line_with_several_times_and_sorts() {
        let text = "[00:30.00][00:10.00] Chorus\n[00:20.00] Verse\r\n";
        assert_eq!(
            read(text),
            [(10_000, "Chorus"), (20_000, "Verse"), (30_000, "Chorus")]
        );
    }

    #[test]
    fn keeps_pauses_and_brackets_in_the_words() {
        let text = "[00:05.00]\n[00:09.00] [Chorus] la la\n[00:12:50] colon fraction\n";
        assert_eq!(
            read(text),
            [
                (5000, ""),
                (9000, "[Chorus] la la"),
                (12_500, "colon fraction")
            ]
        );
    }

    #[test]
    fn a_mark_at_the_start_of_a_file_costs_no_line() {
        assert_eq!(
            read("\u{feff}[00:01.00] a\n[00:02.00] b\n"),
            [(1000, "a"), (2000, "b")]
        );
    }

    #[test]
    fn the_time_of_a_word_is_not_a_word() {
        let text = "[00:01.00] <00:01.00> One <00:01.50> two <00:02.10>\n\
                    [00:03.00]Three [00:03.40]four[00:03.90] five\n\
                    [00:05.00] I <3 you [x2] at [half past]\n";
        assert_eq!(
            read(text),
            [
                (1000, "One two"),
                (3000, "Three four five"),
                (5000, "I <3 you [x2] at [half past]"),
            ]
        );
    }

    #[test]
    fn applies_an_offset() {
        assert_eq!(read("[offset: +500]\n[00:02.00] a\n"), [(1500, "a")]);
        assert_eq!(read("[00:02.00] a\n[offset:-500]\n"), [(2500, "a")]);
        assert_eq!(read("[offset: 5000]\n[00:02.00] a\n"), [(0, "a")]);
    }

    #[test]
    fn takes_out_the_credits_at_either_end() {
        let text = "[00:00.00] 作词 : Somebody\n[00:00.02] 作曲：Somebody Else\n[00:00.10]\n\
                    [00:05.00] First line\n[00:09.00]\n[00:12.00] Piano : in the middle\n\
                    [00:20.00] Last line\n[00:25.00]\n[00:26.00]Drums, Timpani & Gong : A. Player\n\
                    [00:27.00]Recorded at : A Studio\n";
        let lines = without_credits(parse(text));
        let words: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(
            words,
            ["First line", "", "Piano : in the middle", "Last line"]
        );
        assert_eq!(lines[0].at_ms, 5000);
    }

    #[test]
    fn who_sings_a_line_is_not_a_credit() {
        // How a duet says which of the two it is, and that both are.
        let text = "[00:00.00] 作词：Somebody\n[00:05.00] 男：one\n[00:09.00] 女：two\n\
                    [00:12.00] 合：three\n[00:15.00] 男女：four\n";
        let words: Vec<_> = without_credits(parse(text))
            .into_iter()
            .map(|line| line.text)
            .collect();
        assert_eq!(words, ["男：one", "女：two", "合：three", "男女：four"]);
    }

    #[test]
    fn leaves_lyrics_without_credits_alone() {
        // A pause at either end is a pause, and a colon is not always a
        // credit.
        let text = "[00:00.00]\n[00:05.00] She said: stay\n[00:09.00] Ratio 3:1\n[00:12.00]\n";
        let lines = parse(text);
        assert_eq!(without_credits(lines.clone()), lines);
        assert_eq!(without_credits(Vec::new()), Vec::new());
        // Nothing but credits leaves nothing.
        let only = parse("[00:00.00] 作词 : Somebody\n[00:01.00] 作曲 : Somebody\n");
        assert_eq!(without_credits(only), Vec::new());
    }

    #[test]
    fn finds_the_line_being_sung() {
        let lines = parse("[00:10.00] a\n[00:20.00] b\n[00:30.00] c\n");
        assert_eq!(line_at(&lines, 0), None);
        assert_eq!(line_at(&lines, 9_999), None);
        assert_eq!(line_at(&lines, 10_000), Some(0));
        assert_eq!(line_at(&lines, 25_000), Some(1));
        assert_eq!(line_at(&lines, 999_000), Some(2));
        assert_eq!(line_at(&[], 5), None);
    }
}
