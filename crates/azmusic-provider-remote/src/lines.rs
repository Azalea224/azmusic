// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading lines from a program, no more of each than a limit allows.

use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// How reading one line went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line {
    /// A whole line, without its end.
    Whole,
    /// A line longer than the limit: its beginning, as far as the limit
    /// goes.
    Cut,
    /// Nothing more is coming.
    End,
}

/// What becomes of a line that is longer than the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TooLong {
    /// The rest of it is read and dropped, and the next line is whole
    /// again: for a log.
    SkipTheRest,
    /// Reading stops where the limit was reached, with the rest unread:
    /// for whoever gives up on what sends such a line, and must not wait
    /// for an end that may never come.
    Stop,
}

/// How much room for a line is kept from one line to the next, in bytes.
/// A line may be megabytes and most are a few hundred bytes: the room a
/// long one took is given back before the next is waited for, which may
/// be for hours.
pub(crate) const ROOM_KEPT: usize = 256 * 1024;

/// Reads the next line into `into`, which is emptied first, and keeps at
/// most `limit` bytes of it. Never holds more than that and what the
/// reader itself holds, however long the line is; and what `into` held
/// room for beyond [`ROOM_KEPT`] is let go before anything is waited
/// for.
///
/// The last line counts whether or not it has an end. Giving up the wait
/// loses what was read of the line so far.
pub(crate) async fn read_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
    too_long: TooLong,
    into: &mut Vec<u8>,
) -> std::io::Result<Line> {
    into.clear();
    if into.capacity() > ROOM_KEPT {
        *into = Vec::new();
    }
    let mut cut = false;
    let mut any = false;
    loop {
        let held = reader.fill_buf().await?;
        if held.is_empty() {
            return Ok(match (any, cut) {
                (false, _) => Line::End,
                (true, false) => Line::Whole,
                (true, true) => Line::Cut,
            });
        }
        any = true;
        let end = held.iter().position(|byte| *byte == b'\n');
        let part = &held[..end.unwrap_or(held.len())];
        let room = limit - into.len();
        if part.len() > room {
            if too_long == TooLong::Stop {
                into.extend_from_slice(&part[..room]);
                reader.consume(room);
                return Ok(Line::Cut);
            }
            cut = true;
        }
        into.extend_from_slice(&part[..part.len().min(room)]);
        let used = end.map_or(held.len(), |end| end + 1);
        reader.consume(used);
        if end.is_some() {
            if into.last() == Some(&b'\r') && !cut {
                into.pop();
            }
            return Ok(if cut { Line::Cut } else { Line::Whole });
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    async fn all(text: &[u8], limit: usize) -> Vec<(Line, Vec<u8>)> {
        all_of(text, limit, TooLong::SkipTheRest).await
    }

    async fn all_of(text: &[u8], limit: usize, too_long: TooLong) -> Vec<(Line, Vec<u8>)> {
        // A small buffer, so that a line comes in several parts.
        let mut reader = BufReader::with_capacity(4, text);
        let mut lines = Vec::new();
        let mut line = Vec::new();
        loop {
            let how = read_line(&mut reader, limit, too_long, &mut line).await;
            match how.unwrap() {
                Line::End => return lines,
                how => lines.push((how, line.clone())),
            }
        }
    }

    #[tokio::test]
    async fn lines_come_one_at_a_time_without_their_ends() {
        assert_eq!(
            all(b"one\n\ntwo two\r\nthree", 100).await,
            [
                (Line::Whole, b"one".to_vec()),
                (Line::Whole, b"".to_vec()),
                (Line::Whole, b"two two".to_vec()),
                (Line::Whole, b"three".to_vec()),
            ]
        );
        assert_eq!(all(b"", 100).await, []);
        assert_eq!(all(b"\n", 100).await, [(Line::Whole, b"".to_vec())]);
    }

    #[tokio::test]
    async fn a_long_line_is_cut_and_the_next_one_is_whole() {
        assert_eq!(
            all(b"0123456789\nab\n0123456", 6).await,
            [
                (Line::Cut, b"012345".to_vec()),
                (Line::Whole, b"ab".to_vec()),
                (Line::Cut, b"012345".to_vec()),
            ]
        );
        // As long as the limit is not too long.
        assert_eq!(
            all(b"012345\n", 6).await,
            [(Line::Whole, b"012345".to_vec())]
        );
    }

    #[tokio::test]
    async fn the_room_a_long_line_took_is_given_back_before_the_next_is_waited_for() {
        let mut text = vec![b'a'; 4 * ROOM_KEPT];
        text.extend_from_slice(b"\nshort\n");
        // The second line is not there yet, as when a program is quiet.
        let (mut theirs, ours) = tokio::io::duplex(8 * ROOM_KEPT);
        tokio::io::AsyncWriteExt::write_all(&mut theirs, &text[..text.len() - 6])
            .await
            .unwrap();
        let mut reader = BufReader::new(ours);
        let mut line = Vec::new();
        let how = read_line(&mut reader, usize::MAX, TooLong::Stop, &mut line).await;
        assert_eq!(how.unwrap(), Line::Whole);
        assert_eq!(line.len(), 4 * ROOM_KEPT);
        assert!(line.capacity() >= 4 * ROOM_KEPT);

        // Waiting for the next line, nothing of the long one is held.
        {
            let waiting = read_line(&mut reader, usize::MAX, TooLong::Stop, &mut line);
            let quiet = std::time::Duration::from_millis(50);
            assert!(tokio::time::timeout(quiet, waiting).await.is_err());
        }
        assert_eq!(line.capacity(), 0);

        tokio::io::AsyncWriteExt::write_all(&mut theirs, b"short\n")
            .await
            .unwrap();
        let how = read_line(&mut reader, usize::MAX, TooLong::Stop, &mut line).await;
        assert_eq!(
            (how.unwrap(), line.as_slice()),
            (Line::Whole, &b"short"[..])
        );
        assert!(line.capacity() <= ROOM_KEPT);

        // A line of an ordinary length keeps its room for the next.
        let mut reader = BufReader::new(&b"0123456789\nab\n"[..]);
        let mut line = Vec::new();
        read_line(&mut reader, 100, TooLong::Stop, &mut line)
            .await
            .unwrap();
        let room = line.capacity();
        read_line(&mut reader, 100, TooLong::Stop, &mut line)
            .await
            .unwrap();
        assert_eq!(line.capacity(), room);
    }

    #[tokio::test]
    async fn reading_can_stop_where_a_line_became_too_long() {
        // No end of the line is waited for: what follows is still there,
        // and nobody who stops here reads it as a line.
        assert_eq!(
            all_of(b"0123456789", 6, TooLong::Stop).await,
            [
                (Line::Cut, b"012345".to_vec()),
                (Line::Whole, b"6789".to_vec()),
            ]
        );
        assert_eq!(
            all_of(b"012345\nab", 6, TooLong::Stop).await,
            [
                (Line::Whole, b"012345".to_vec()),
                (Line::Whole, b"ab".to_vec()),
            ]
        );
    }
}
