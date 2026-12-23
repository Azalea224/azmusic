// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading synced lyrics in the LRC format: lines of text, each with the
//! time it is sung at, as in `[01:12.50] And so it goes`.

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
/// offset makes the lyrics come sooner. A line that cannot be read is
/// skipped.
pub(crate) fn parse(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut offset_ms: i64 = 0;
    for raw in text.lines() {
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
        for at_ms in times {
            lines.push(Line {
                at_ms,
                text: rest.to_owned(),
            });
        }
    }
    for line in &mut lines {
        line.at_ms = line.at_ms.saturating_add_signed(-offset_ms);
    }
    lines.sort_by_key(|line| line.at_ms);
    lines
}

/// The line being sung at `position_ms`: the last one that has started.
/// `None` before the first line.
pub(crate) fn line_at(lines: &[Line], position_ms: u64) -> Option<usize> {
    lines
        .partition_point(|line| line.at_ms <= position_ms)
        .checked_sub(1)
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
    fn applies_an_offset() {
        assert_eq!(read("[offset: +500]\n[00:02.00] a\n"), [(1500, "a")]);
        assert_eq!(read("[00:02.00] a\n[offset:-500]\n"), [(2500, "a")]);
        assert_eq!(read("[offset: 5000]\n[00:02.00] a\n"), [(0, "a")]);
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
