// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The recent lines of azmusic's log, kept in memory for the diagnostics
//! page.
//!
//! [`LogBuffer`] is only the place the lines are kept. Whoever sets up
//! logging writes to it (the binary, with a layer beside the one that
//! prints to standard error) and whoever shows the log reads from it (the
//! interface). It is here, and not with either of them, because both
//! already depend on this crate and it needs nothing they have: no Qt and
//! no logging framework. It is not part of the [`App`](crate::App): the
//! log is the process's, not the player's.
//!
//! Nothing here looks at what a line says. That no line carries a secret
//! is the promise of whoever writes it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use tokio::sync::Notify;

/// How serious a line is, most serious first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Something failed.
    Error,
    /// Something is not as it should be, and azmusic carries on.
    Warn,
    /// Something worth knowing happened.
    Info,
    /// Detail for whoever is looking for a fault.
    Debug,
    /// More detail still.
    Trace,
}

impl LogLevel {
    /// The level in capitals, as logs print it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// Its number, counted from 0 for the first line ever kept. Later
    /// lines have higher numbers, and no number is used twice.
    pub number: u64,
    /// When it was written.
    pub time: SystemTime,
    /// How serious it is.
    pub level: LogLevel,
    /// Which part of the program wrote it, such as `azmusic_core::app`.
    pub source: String,
    /// What it says, on one line.
    pub text: String,
}

#[derive(Debug)]
struct Kept {
    lines: VecDeque<LogLine>,
    /// The number the next line gets.
    next: u64,
}

#[derive(Debug)]
struct Shared {
    kept: Mutex<Kept>,
    capacity: usize,
    /// Woken when a line is kept.
    grown: Notify,
}

/// The last lines of the log, up to a fixed number of them. Cheap to
/// clone; all clones share the same lines.
///
/// Writing a line takes a lock for as long as it takes to put the line in
/// a queue, and does nothing else, so it is safe to do from wherever a
/// line is logged.
#[derive(Debug, Clone)]
pub struct LogBuffer {
    shared: Arc<Shared>,
}

/// How many lines the diagnostics page keeps. At a hundred or so bytes a
/// line, a few hundred kilobytes when full.
pub const LOG_LINES: usize = 2000;

/// The longest a kept line may be, in bytes. A line is for reading; one
/// far longer than this is something dumped whole, and two thousand of
/// those would be a lot to hold.
const LONGEST_LINE: usize = 4000;

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new(LOG_LINES)
    }
}

impl LogBuffer {
    /// A buffer that keeps the last `capacity` lines (at least one).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            shared: Arc::new(Shared {
                kept: Mutex::new(Kept {
                    lines: VecDeque::with_capacity(capacity),
                    next: 0,
                }),
                capacity,
                grown: Notify::new(),
            }),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        // A line half written by a thread that panicked is still a line.
        self.shared
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keeps a line, dropping the oldest when the buffer is full. A line
    /// break in `text` becomes a space, so that a line stays a line.
    pub fn push(&self, level: LogLevel, source: &str, text: &str) {
        let mut text: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        if let Some((end, _)) = text.char_indices().find(|(at, _)| *at >= LONGEST_LINE) {
            text.truncate(end);
            text.push('…');
        }
        {
            let mut kept = self.kept();
            if kept.lines.len() >= self.shared.capacity {
                kept.lines.pop_front();
            }
            let number = kept.next;
            kept.next += 1;
            kept.lines.push_back(LogLine {
                number,
                time: SystemTime::now(),
                level,
                source: source.to_owned(),
                text,
            });
        }
        self.shared.grown.notify_waiters();
    }

    /// The kept lines numbered `from` or later, oldest first, and the
    /// number to ask from next time. Lines dropped or cleared in between
    /// are simply not there.
    pub fn since(&self, from: u64) -> (Vec<LogLine>, u64) {
        let kept = self.kept();
        // Numbers rise by one along the queue, so the place of `from` is
        // its distance from the first line's number.
        let skip = kept
            .lines
            .front()
            .map_or(0, |first| from.saturating_sub(first.number));
        let skip = usize::try_from(skip).unwrap_or(usize::MAX);
        (kept.lines.iter().skip(skip).cloned().collect(), kept.next)
    }

    /// Every kept line, oldest first.
    pub fn lines(&self) -> Vec<LogLine> {
        self.since(0).0
    }

    /// The number the next line will get: how many lines have ever been
    /// kept.
    pub fn next_number(&self) -> u64 {
        self.kept().next
    }

    /// Forgets every kept line. Numbering carries on.
    pub fn clear(&self) {
        self.kept().lines.clear();
    }

    /// Waits for a line numbered `from` or later to be kept. Returns at
    /// once when there already is one.
    pub async fn grown_past(&self, from: u64) {
        loop {
            // Registered before looking, so a line kept in between is not
            // missed.
            let grown = self.shared.grown.notified();
            tokio::pin!(grown);
            grown.as_mut().enable();
            if self.kept().next > from {
                return;
            }
            grown.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn texts(lines: &[LogLine]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn keeps_only_the_last_lines() {
        let log = LogBuffer::new(3);
        for n in 0..5 {
            log.push(LogLevel::Info, "test", &format!("line {n}"));
        }
        let lines = log.lines();
        assert_eq!(texts(&lines), ["line 2", "line 3", "line 4"]);
        assert_eq!(
            lines.iter().map(|line| line.number).collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert_eq!(lines[0].level, LogLevel::Info);
        assert_eq!(lines[0].source, "test");
    }

    #[test]
    fn hands_out_what_is_new_since_a_number() {
        let log = LogBuffer::new(3);
        assert_eq!(log.since(0), (Vec::new(), 0));
        log.push(LogLevel::Warn, "test", "a");
        log.push(LogLevel::Warn, "test", "b");
        let (lines, next) = log.since(0);
        assert_eq!((texts(&lines), next), (vec!["a", "b"], 2));
        assert_eq!(log.since(next), (Vec::new(), 2));

        log.push(LogLevel::Warn, "test", "c");
        let (lines, next) = log.since(next);
        assert_eq!((texts(&lines), next), (vec!["c"], 3));

        // More arrived than fit: the oldest of them are gone, and what is
        // left is still in order.
        for text in ["d", "e", "f", "g"] {
            log.push(LogLevel::Warn, "test", text);
        }
        let (lines, next) = log.since(next);
        assert_eq!((texts(&lines), next), (vec!["e", "f", "g"], 7));
        // Asking from before what is kept gives what is kept.
        assert_eq!(texts(&log.since(1).0), ["e", "f", "g"]);
        // Asking from a number not reached yet gives nothing.
        assert_eq!(log.since(99), (Vec::new(), 7));
    }

    #[test]
    fn clearing_forgets_the_lines_and_keeps_counting() {
        let log = LogBuffer::new(3);
        log.push(LogLevel::Error, "test", "a");
        log.clear();
        assert_eq!(log.since(0), (Vec::new(), 1));
        assert_eq!(log.next_number(), 1);
        log.push(LogLevel::Error, "test", "b");
        let (lines, next) = log.since(0);
        assert_eq!((texts(&lines), next), (vec!["b"], 2));
        assert_eq!(lines[0].number, 1);
    }

    #[test]
    fn a_line_stays_one_line_of_a_sensible_length() {
        let log = LogBuffer::new(3);
        log.push(LogLevel::Info, "test", "one\ntwo\r\nthree");
        assert_eq!(log.lines()[0].text, "one two  three");

        log.push(LogLevel::Info, "test", &"é".repeat(LONGEST_LINE));
        let long = &log.lines()[1].text;
        assert!(long.ends_with('…'));
        assert_eq!(long.len(), LONGEST_LINE + '…'.len_utf8());
    }

    #[test]
    fn levels_are_ordered_most_serious_first() {
        assert!(LogLevel::Error < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Info);
        assert!(LogLevel::Info < LogLevel::Debug);
        assert_eq!(LogLevel::Warn.name(), "WARN");
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_a_line_ends_when_one_is_kept() {
        let log = LogBuffer::new(3);
        log.push(LogLevel::Info, "test", "a");
        // One is already there.
        log.grown_past(0).await;

        let waiting = tokio::spawn({
            let log = log.clone();
            async move { log.grown_past(1).await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!waiting.is_finished());
        log.push(LogLevel::Info, "test", "b");
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("woken by the line")
            .expect("did not panic");
    }
}
