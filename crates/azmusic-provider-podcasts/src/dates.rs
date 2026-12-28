// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! When an episode came out and how long it runs, as feeds write them.
//!
//! The standard is RFC 2822's `Tue, 15 Dec 2026 21:00:00 +0000`. Feeds
//! leave out the weekday or give the wrong one, write months in full, drop
//! the seconds, name time zones, or write ISO 8601. All of that is read.

/// A moment, and how far from Greenwich whoever wrote it down was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Moment {
    /// Seconds since 1970, in UTC.
    pub(crate) at: i64,
    /// Minutes east of Greenwich.
    pub(crate) offset: i32,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const DAY: i64 = 24 * 60 * 60;

/// The longest an episode is believed to run: four days.
const LONGEST: u64 = 4 * 24 * 60 * 60;

/// Reads a date. `None` for one that cannot be made out, or of a year no
/// podcast is from.
pub(crate) fn read(text: &str) -> Option<Moment> {
    let text = text.trim();
    // Dates are short; anything else is not searched for one.
    if text.len() > 64 || !text.is_ascii() {
        return None;
    }
    let (year, month, day, rest) = iso_day(text).or_else(|| written_day(text))?;
    if !(1990..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (seconds, offset) = time_of_day(&rest);
    Some(Moment {
        at: days_from_civil(year, month, day) * DAY + seconds - i64::from(offset) * 60,
        offset,
    })
}

/// `2026-12-15`, and what comes after it.
fn iso_day(text: &str) -> Option<(i64, i64, i64, String)> {
    let day = text.get(..10)?;
    let mut parts = day.split('-');
    let (year, month, date) = (parts.next()?, parts.next()?, parts.next()?);
    if year.len() != 4 {
        return None;
    }
    let rest = text[10..].trim_start_matches(['T', 't']);
    Some((
        year.parse().ok()?,
        month.parse().ok()?,
        date.parse().ok()?,
        // `21:00:00Z` and `21:00:00+01:00` have no space before the zone.
        rest.replace(['Z', 'z'], " Z ")
            .replace('+', " +")
            .replace('-', " -"),
    ))
}

/// `Tue, 15 Dec 2026` or `December 15, 2026`, and what comes after it. Or
/// `Tue Dec 15 21:00:00 GMT 2026`, as `date` prints it, and what comes
/// before the year.
fn written_day(text: &str) -> Option<(i64, i64, i64, String)> {
    let spaced = text.replace(',', " ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let month_at = words.iter().position(|word| month(word).is_some())?;
    let month = month(words[month_at])?;
    let number = |at: Option<usize>| words.get(at?)?.parse::<i64>().ok();
    let before = number(month_at.checked_sub(1));
    let (day, rest) = match before {
        Some(day) => (day, words.get(month_at + 1..)?),
        None => (number(Some(month_at + 1))?, words.get(month_at + 2..)?),
    };
    let (written, rest) = match rest {
        [clock, .., year] if clock.contains(':') => (year, &rest[..rest.len() - 1]),
        [year, rest @ ..] => (year, rest),
        [] => return None,
    };
    let year = match written.parse().ok()? {
        year @ 0..=69 if written.len() == 2 => year + 2000,
        year @ 70..=99 => year + 1900,
        year => year,
    };
    Some((year, month, day, rest.join(" ")))
}

/// The number of a month by its name, in full or cut short.
fn month(word: &str) -> Option<i64> {
    let start = word.get(..3)?;
    let known = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(start))?;
    i64::try_from(known + 1).ok()
}

/// The seconds into the day, and the minutes east of Greenwich. What is
/// not said, or cannot be made out, is midnight and Greenwich.
fn time_of_day(text: &str) -> (i64, i32) {
    let mut words = text.split_whitespace();
    let clock = words.next().unwrap_or_default();
    let mut seconds = 0;
    for (part, each) in clock.split(':').zip([3600, 60, 1]) {
        let part = part.split('.').next().unwrap_or_default();
        match part.parse::<i64>() {
            Ok(number) if (0..=60).contains(&number) => seconds += number * each,
            _ => return (0, 0),
        }
    }
    let offset = words.next().map_or(0, zone);
    (seconds.min(DAY), offset)
}

fn zone(word: &str) -> i32 {
    let hours = match word.to_ascii_uppercase().as_str() {
        "EDT" => -4,
        "EST" | "CDT" => -5,
        "CST" | "MDT" => -6,
        "MST" | "PDT" => -7,
        "PST" => -8,
        "BST" | "CET" => 1,
        "CEST" => 2,
        other => return numbered_zone(other).unwrap_or(0),
    };
    hours * 60
}

/// `+0100`, `-05:30` or `+01`, in minutes.
fn numbered_zone(word: &str) -> Option<i32> {
    let sign = match word.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let mut digits = word[1..].replace(':', "");
    if digits.len() == 2 {
        digits.push_str("00");
    }
    if digits.len() != 4 {
        return None;
    }
    let number: i32 = digits.parse().ok()?;
    let minutes = number / 100 * 60 + number % 100;
    (minutes <= 14 * 60).then_some(sign * minutes)
}

/// Days from 1970 to a day of the Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    // The year begins in March here, which puts the odd day at its end.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + days - 719_468
}

/// The year, the month and the day a number of days from 1970 is.
fn civil_from_days(days: i64) -> (i64, usize, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = (shifted + 2) % 12;
    let year = year + era * 400 + i64::from(month < 2);
    (year, usize::try_from(month).unwrap_or(0), day)
}

/// The day of a moment where it was written down, for a list: `Dec 15`,
/// and with the year when that is not the year of `now`.
pub(crate) fn day(moment: Moment, now: i64) -> String {
    let local = moment.at.saturating_add(i64::from(moment.offset) * 60);
    let (year, month, day) = civil_from_days(local.div_euclid(DAY));
    let name = MONTHS.get(month).copied().unwrap_or_default();
    if civil_from_days(now.div_euclid(DAY)).0 == year {
        format!("{name} {day}")
    } else {
        format!("{name} {day}, {year}")
    }
}

/// How long an episode runs, in seconds: `5400`, `90:00`, `1:30:00`, any
/// of them with a fraction. `None` for nothing, and for what cannot be.
pub(crate) fn length(text: &str) -> Option<u32> {
    let text = text.trim();
    let whole = text.split_once('.').map_or(text, |(whole, _)| whole);
    let mut seconds: u64 = 0;
    let mut parts = 0;
    for part in whole.split(':') {
        let number: u32 = part.trim().parse().ok()?;
        seconds = seconds.checked_mul(60)?.checked_add(number.into())?;
        parts += 1;
    }
    if parts > 3 || seconds == 0 || seconds > LONGEST {
        return None;
    }
    u32::try_from(seconds).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 15 December 2026, 21:00 in Greenwich.
    const THEN: i64 = 1_797_368_400;

    #[test]
    fn the_usual_ways_to_write_a_date_are_all_read() {
        for text in [
            "Tue, 15 Dec 2026 21:00:00 +0000",
            "Tue, 15 Dec 2026 21:00:00 GMT",
            "15 Dec 2026 21:00:00 GMT",
            "Mon, 15 December 2026 21:00 UT",
            " Tue,15 Dec 26 21:00:00 Z",
            "Tue, 15 Dec 2026 16:00:00 EST",
            "Tue, 15 Dec 2026 14:00:00 -0700",
            "Wed, 16 Dec 2026 02:30:00 +05:30",
            "Dec 15, 2026 21:00:00",
            "2026-12-15T21:00:00Z",
            "2026-12-15T22:00:00.000+01:00",
            "2026-12-15T16:00:00-05:00",
            "2026-12-15 21:00:00",
            "2026-12-15T22:00:00+01",
            "Tue Dec 15 21:00:00 2026",
            "Tue Dec 15 16:00:00 EST 2026",
        ] {
            assert_eq!(read(text).map(|moment| moment.at), Some(THEN), "{text}");
        }
        // A day alone is that day.
        for text in ["15 Dec 2026", "2026-12-15", "Tue, 15 Dec 2026 soon"] {
            let at = read(text).map(|moment| moment.at);
            assert_eq!(at, Some(THEN - 21 * 3600), "{text}");
        }
    }

    #[test]
    fn what_is_no_date_is_none() {
        for text in [
            "",
            "yesterday",
            "Tue, 15 Dec",
            "Tue, 45 Dec 2026 21:00:00 GMT",
            "15 Dec 0001 00:00:00 GMT",
            "15 Dec 99999999999999999999",
            "2026-13-15",
            "-000-12-15",
            "2026-1é-15",
            "Dec",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn a_day_is_the_one_where_it_was_written() {
        let late = read("Wed, 16 Dec 2026 02:30:00 +05:30").expect("a date");
        assert_eq!(day(late, THEN), "Dec 16");
        assert_eq!(day(late, THEN + 60 * DAY), "Dec 16, 2026");
        for (text, wanted) in [
            ("1 Jan 2027 00:00:00 GMT", "Jan 1, 2027"),
            ("29 Feb 2024 12:00:00 GMT", "Feb 29, 2024"),
            ("31 Dec 1999 23:59:59 GMT", "Dec 31, 1999"),
            ("1 Mar 2000 00:00:00 GMT", "Mar 1, 2000"),
        ] {
            assert_eq!(day(read(text).expect("a date"), THEN), wanted);
        }
    }

    #[test]
    fn a_length_is_read_in_each_of_its_forms() {
        for (text, wanted) in [
            ("5400", 5400),
            ("90:00", 5400),
            ("1:30:00", 5400),
            ("01:30:00.250", 5400),
            (" 42 ", 42),
            ("0:42", 42),
        ] {
            assert_eq!(length(text), Some(wanted), "{text}");
        }
        for text in [
            "",
            "0",
            "00:00",
            "an hour",
            "-5",
            "1:2:3:4",
            "99999999999",
            "4000000",
        ] {
            assert_eq!(length(text), None, "{text}");
        }
    }
}
