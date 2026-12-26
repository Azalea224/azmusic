// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What saved files are called.
//!
//! A provider writes a song under a plain name the core makes from the
//! track's id alone, its *stem*: see
//! [`SaveTarget`](azmusic_provider::SaveTarget). Once the core has
//! checked what was written, it gives the files a name a person can
//! read, `<artists> - <title> [<stem>].<ending>`, so that they are
//! ordinary files someone can copy elsewhere. The part in front goes
//! through [`tidy`], the one place where what a service says about a
//! song gets near a path, and the stem in brackets keeps two songs of
//! one name apart.
//!
//! Whatever the index says a file is called is held to [`part_of`]
//! before it is opened or removed.

use azmusic_model::{Track, TrackId};
use azmusic_provider::is_extension;
use sha2::{Digest, Sha256};

/// How many characters a stem has.
const STEM_LENGTH: usize = 32;

/// The marks kept in a readable name beside letters, digits and spaces.
const KEPT: &str = "-_.,'()&!+";

/// About how many bytes of a readable name are kept. With the stem and
/// the ending behind it, a name stays well under the 255 bytes a file
/// system allows.
const LONGEST: usize = 100;

/// What a readable name with nothing left in it becomes.
const NAMELESS: &str = "song";

/// Which of a track's files one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The audio.
    Audio,
    /// The cover.
    Cover,
}

/// The plain name a track's files are written under: lowercase letters
/// and digits made from its id, the same every time. The id itself never
/// becomes part of a path.
pub(crate) fn stem_of(id: &TrackId) -> String {
    digest("saved track", &id.to_string())
}

/// A digest of `text`, as lowercase letters and digits. `of` says what
/// kind of thing it is, so that one text gives another digest as another
/// kind.
pub(crate) fn digest(of: &str, text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(of.as_bytes());
    hash.update([0]);
    hash.update(text.as_bytes());
    let hex: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    hex[..STEM_LENGTH].to_owned()
}

/// Whether `text` is shaped as a stem, and so any [`digest`], is.
pub(crate) fn is_stem(text: &str) -> bool {
    text.len() == STEM_LENGTH
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a file or folder of this name is what a save leaves while it
/// is being made: a stem, a dot and anything, which is what a provider
/// writes and nothing else in the folder is called.
pub(crate) fn is_unfinished(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(stem, rest)| is_stem(stem) && !rest.is_empty())
}

/// Whether a file or folder of this name belongs to the save of the
/// track with this stem while it is being made.
pub(crate) fn is_under(stem: &str, name: &str) -> bool {
    name.strip_prefix(stem)
        .is_some_and(|rest| rest.starts_with('.'))
}

/// Text made fit to be the front of a file's name.
///
/// Every character that is not a letter or a digit, of any writing, a
/// space or one of `-_.,'()&!+` becomes `_`: a slash, a control
/// character and a mark that turns the direction of writing round among
/// them. Several spaces become one. Spaces, dots and dashes are taken
/// off the front and spaces and dots off the end, so the name is neither
/// hidden nor read as an option by a program it is handed to. It is cut
/// to about a hundred bytes, between characters, and what would be empty
/// is called `song`.
pub(crate) fn tidy(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for found in text.chars() {
        let kept = if found == ' ' || found.is_alphanumeric() || KEPT.contains(found) {
            found
        } else {
            '_'
        };
        if kept == ' ' && plain.ends_with(' ') {
            continue;
        }
        plain.push(kept);
    }
    let front = plain.trim_start_matches([' ', '.', '-']);
    let mut end = front.len().min(LONGEST);
    while !front.is_char_boundary(end) {
        end -= 1;
    }
    let cut = front[..end].trim_end_matches([' ', '.']);
    if cut.is_empty() {
        NAMELESS.to_owned()
    } else {
        cut.to_owned()
    }
}

/// The readable front of the names of a track's files: its artists and
/// its title, through [`tidy`].
pub(crate) fn readable(track: &Track) -> String {
    let artists = track.artist_line();
    if artists.trim().is_empty() {
        tidy(&track.title)
    } else {
        tidy(&format!("{artists} - {}", track.title))
    }
}

/// The name a file is kept under once it has been checked:
/// `<front> [<stem>].<ending>`, with `cover.` before a cover's ending.
/// `front` is to come from [`readable`].
pub(crate) fn lasting(front: &str, stem: &str, part: Part, ending: &str) -> String {
    match part {
        Part::Audio => format!("{front} [{stem}].{ending}"),
        Part::Cover => format!("{front} [{stem}].cover.{ending}"),
    }
}

/// What the file of this name is to the track with this stem, and its
/// ending. `None` for a name that is not one of that track's: anything
/// but a single plain name, in either the form a provider writes
/// (`<stem>.<ending>`) or the lasting one.
///
/// Every name read from the index goes through this before a file is
/// opened or removed, so an index that was tampered with can neither
/// name a file outside the folder nor one of another track.
pub(crate) fn part_of<'a>(stem: &str, name: &'a str) -> Option<(Part, &'a str)> {
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\0'])
        && !name.chars().any(char::is_control);
    if !plain || !is_stem(stem) {
        return None;
    }
    let tail = match name.strip_prefix(stem) {
        Some(rest) => rest.strip_prefix('.')?,
        None => {
            let mark = format!(" [{stem}].");
            let at = name.rfind(&mark).filter(|at| *at > 0)?;
            &name[at + mark.len()..]
        }
    };
    match tail.strip_prefix("cover.") {
        Some(ending) => is_extension(ending).then_some((Part::Cover, ending)),
        None => is_extension(tail).then_some((Part::Audio, tail)),
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{ArtistRef, Artwork, LikeStatus};

    use super::*;

    fn track(artists: &[&str], title: &str) -> Track {
        Track {
            id: "fake:t1".parse().expect("a valid id"),
            title: title.to_owned(),
            artists: artists
                .iter()
                .map(|name| ArtistRef {
                    id: None,
                    name: (*name).to_owned(),
                })
                .collect(),
            album: None,
            duration: None,
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        }
    }

    #[test]
    fn a_stem_is_plain_the_same_every_time_and_another_for_another_track() {
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        let stem = stem_of(&id);
        assert_eq!(stem, stem_of(&id));
        assert!(is_stem(&stem), "{stem}");
        // Files already saved are called after it: it may never change.
        assert_eq!(
            stem_of(&"fake:t1".parse().unwrap()),
            "4056251da21ce9f3443eeb45cf862bf6"
        );
        assert!(azmusic_provider::SaveTarget::new("/music", stem.clone()).is_some());
        // An id that tries to be a path leaves nothing of itself.
        let odd: TrackId = "local:../../etc/passwd".parse().unwrap();
        assert!(is_stem(&stem_of(&odd)));
        assert_ne!(stem_of(&odd), stem);
        // The provider is part of what is hashed.
        let twin: TrackId = "tidal:dQw4w9WgXcQ".parse().unwrap();
        assert_ne!(stem_of(&twin), stem);
    }

    #[test]
    fn a_readable_name_is_artists_and_title() {
        assert_eq!(
            readable(&track(
                &["Nadia Rowe", "Koji Arai"],
                "Paper Lanterns (Live)"
            )),
            "Nadia Rowe, Koji Arai - Paper Lanterns (Live)"
        );
        assert_eq!(readable(&track(&[], "Paper Lanterns")), "Paper Lanterns");
        assert_eq!(readable(&track(&[" "], "Paper Lanterns")), "Paper Lanterns");
        assert_eq!(readable(&track(&[], "")), "song");
        assert_eq!(readable(&track(&[""], "  ")), "song");
    }

    #[test]
    fn nothing_that_means_something_in_a_path_is_left_in_a_name() {
        for (hostile, tidied) in [
            ("../../x", "_.._x"),
            ("/etc/passwd", "_etc_passwd"),
            (".hidden", "hidden"),
            ("...", "song"),
            ("-rf *", "rf _"),
            ("- . -name", "name"),
            ("a\0b\nc\td\u{7f}e", "a_b_c_d_e"),
            ("a\\b:c*d?e\"f<g>h|i", "a_b_c_d_e_f_g_h_i"),
            ("  many    spaces  ", "many spaces"),
            ("ends with dots...", "ends with dots"),
            ("", "song"),
            ("   ", "song"),
            ("[brackets] {and} #more", "_brackets_ _and_ _more"),
            ("kept -_.,'()&!+ marks", "kept -_.,'()&!+ marks"),
            // A mark that turns the writing round, to make an ending
            // look like another.
            ("song\u{202e}3pm.exe", "song_3pm.exe"),
            ("non\u{a0}breaking", "non_breaking"),
        ] {
            assert_eq!(tidy(hostile), tidied, "{hostile:?}");
        }
    }

    #[test]
    fn letters_of_any_writing_are_kept() {
        for text in [
            "Żółć",
            "夜に駆ける",
            "밤편지",
            "שיר לשלום",
            "أغنية",
            "Ελληνικά 12",
            "देवनागरी",
            "เพลง",
        ] {
            assert_eq!(tidy(text), text);
        }
    }

    #[test]
    fn a_long_name_is_cut_between_characters() {
        let long = "a".repeat(500);
        assert_eq!(tidy(&long).len(), LONGEST);
        // Three bytes a character: a hundred bytes would cut one in two.
        let wide = "夜".repeat(200);
        let cut = tidy(&wide);
        assert_eq!(cut.len(), 99);
        assert!(cut.chars().all(|c| c == '夜'));
        // What the cut leaves at the end is tidied too.
        let spaced = format!("{} {}", "a".repeat(99), "b".repeat(50));
        assert_eq!(tidy(&spaced), "a".repeat(99));
        // And with the rest of the name it fits any file system.
        let stem = stem_of(&"fake:t1".parse().unwrap());
        assert!(lasting(&tidy(&long), &stem, Part::Cover, "jpeg").len() < 200);
    }

    #[test]
    fn hostile_songs_end_as_plain_names_of_their_own_track() {
        let stem = stem_of(&"fake:t1".parse().unwrap());
        let long = "x".repeat(500);
        for title in [
            "../../x",
            "/etc/passwd",
            ".bashrc",
            "a\0b\r\nc",
            long.as_str(),
            "",
            "שיר \u{202e}gnp.exe",
            "夜に駆ける",
            "a [b].flac",
            "..",
        ] {
            for artists in [&[][..], &["../..", "/"][..], &["Nadia Rowe"][..]] {
                let front = readable(&track(artists, title));
                for (part, ending) in [(Part::Audio, "opus"), (Part::Cover, "jpg")] {
                    let name = lasting(&front, &stem, part, ending);
                    assert_eq!(part_of(&stem, &name), Some((part, ending)), "{name:?}");
                    let path = std::path::Path::new("/music/files").join(&name);
                    assert_eq!(path.parent(), Some(std::path::Path::new("/music/files")));
                    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(&*name));
                    assert!(!name.starts_with(['.', '-']), "{name:?}");
                    assert!(!is_unfinished(&name), "{name:?}");
                }
            }
        }
    }

    #[test]
    fn a_name_is_a_tracks_own_or_it_is_nothing() {
        let stem = stem_of(&"fake:t1".parse().unwrap());
        let other = stem_of(&"fake:t2".parse().unwrap());
        // What a provider writes, and what it is kept as.
        let written = format!("{stem}.flac");
        assert_eq!(part_of(&stem, &written), Some((Part::Audio, "flac")));
        let cover = format!("{stem}.cover.png");
        assert_eq!(part_of(&stem, &cover), Some((Part::Cover, "png")));
        let kept = format!("Nadia Rowe - Lanterns [{stem}].flac");
        assert_eq!(part_of(&stem, &kept), Some((Part::Audio, "flac")));

        for name in [
            String::new(),
            ".".into(),
            "..".into(),
            format!("../{stem}.flac"),
            format!("sub/{stem}.flac"),
            format!("/etc/{stem}.flac"),
            format!("x [{stem}].flac/../../y"),
            format!(".x [{stem}].flac"),
            format!("x\n [{stem}].flac"),
            format!(" [{stem}].flac"),
            format!("x [{stem}]"),
            format!("x [{stem}].part"),
            format!("x [{stem}].cover"),
            format!("x [{stem}].flac.exe"),
            format!("x [{stem}].cover.cover.png"),
            stem.to_string(),
            format!("{stem}.part"),
            format!("{stem}x.flac"),
            // Another track's file.
            format!("{other}.flac"),
            format!("x [{other}].flac"),
            "passwd".into(),
        ] {
            assert_eq!(part_of(&stem, &name), None, "{name:?}");
        }
        // And nothing is anybody's under a stem that is not one.
        assert_eq!(part_of("..", "...flac"), None);
        assert_eq!(part_of("", ".flac"), None);
    }

    #[test]
    fn only_what_a_save_writes_looks_unfinished() {
        let stem = stem_of(&"fake:t1".parse().unwrap());
        for name in [
            format!("{stem}.opus"),
            format!("{stem}.cover.jpg"),
            format!("{stem}.part"),
            format!("{stem}.f251.webm.part"),
        ] {
            assert!(is_unfinished(&name), "{name}");
            assert!(is_under(&stem, &name), "{name}");
        }
        for name in [
            format!("Nadia Rowe - Lanterns [{stem}].opus"),
            stem.to_string(),
            format!("{stem}."),
            format!("{}.opus", &stem[1..]),
            format!("{}.opus", stem.to_uppercase()),
            "notes.txt".into(),
            "library.json".into(),
        ] {
            assert!(!is_unfinished(&name), "{name}");
        }
        assert!(!is_under(&stem, &format!("{stem}x.opus")));
        assert!(!is_under(&stem, "other.opus"));
    }
}
