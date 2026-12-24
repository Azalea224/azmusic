// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Text formatting shared by the bridge objects.

use std::time::Duration;

/// A duration as a clock: `3:07`, or `1:02:03` from an hour up.
pub(crate) fn clock(duration: Duration) -> String {
    let total = duration.as_secs();
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A length in words, to the minute: `44 min`, `1 hr`, `1 hr 3 min`. It
/// is how a list of podcast episodes gives it, since the service says no
/// more than the minute; under a minute is `1 min`.
pub(crate) fn minutes(duration: Duration) -> String {
    let total = duration.as_secs().saturating_add(30) / 60;
    match (total / 60, total % 60) {
        (0, minutes) => format!("{} min", minutes.max(1)),
        (hours, 0) => format!("{hours} hr"),
        (hours, minutes) => format!("{hours} hr {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_long_length_in_words() {
        assert_eq!(minutes(Duration::from_secs(44 * 60)), "44 min");
        assert_eq!(minutes(Duration::from_secs(3600)), "1 hr");
        assert_eq!(minutes(Duration::from_secs(63 * 60)), "1 hr 3 min");
        assert_eq!(minutes(Duration::from_secs(121 * 60 + 29)), "2 hr 1 min");
        assert_eq!(minutes(Duration::from_secs(20)), "1 min");
    }

    #[test]
    fn formats_minutes_and_seconds() {
        assert_eq!(clock(Duration::ZERO), "0:00");
        assert_eq!(clock(Duration::from_secs(7)), "0:07");
        assert_eq!(clock(Duration::from_secs(187)), "3:07");
        assert_eq!(clock(Duration::from_millis(59_999)), "0:59");
    }

    #[test]
    fn adds_hours_only_when_needed() {
        assert_eq!(clock(Duration::from_secs(3599)), "59:59");
        assert_eq!(clock(Duration::from_secs(3600)), "1:00:00");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }
}
