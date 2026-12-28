// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The smallest files of each format the tag reader takes for one, silent
//! or without any sound in them, and tags to put into them. They are not
//! proof that the reader copes with what real programs write.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use lofty::config::WriteOptions;
use lofty::file::FileType;
use lofty::tag::{ItemKey, Tag, TagExt as _};

/// A folder of a test's own, removed with everything in it.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("azmusic-local-test-{}-{count}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        // As the provider will see it, should the folder for such things
        // be behind a link.
        Self(path.canonicalize().unwrap())
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    /// Writes a file and the folders it is in.
    pub(super) fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A tag of the kind the file's format prefers.
pub(super) fn tag_of(path: &Path, items: &[(ItemKey, &str)]) -> Tag {
    let format = FileType::from_path(path).unwrap();
    let mut tag = Tag::new(format.primary_tag_type());
    for (key, text) in items {
        assert!(tag.insert_text(*key, (*text).to_owned()), "{key:?}");
    }
    tag
}

pub(super) fn save(tag: &Tag, path: &Path) {
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

pub(super) fn tag(path: &Path, items: &[(ItemKey, &str)]) {
    save(&tag_of(path, items), path);
}

/// Silence: one channel of 8000 one-byte samples a second.
pub(super) fn wav(seconds: u32) -> Vec<u8> {
    let sound = vec![0x80; 8000 * seconds as usize];
    let length = u32::try_from(sound.len()).unwrap();
    let mut file = b"RIFF".to_vec();
    file.extend((36 + length).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend(8000_u32.to_le_bytes());
    file.extend(8000_u32.to_le_bytes());
    file.extend(b"\x01\0\x08\0data");
    file.extend(length.to_le_bytes());
    file.extend(sound);
    file
}

/// Empty frames of 1152 samples at 44100 a second and 128 kbit/s.
pub(super) fn mp3(frames: usize) -> Vec<u8> {
    let mut frame = vec![0xff, 0xfb, 0x90, 0x00];
    frame.resize(417, 0);
    frame.repeat(frames)
}

/// A header that promises so many seconds of CD sound, and none of it.
pub(super) fn flac(seconds: u32) -> Vec<u8> {
    let mut file = b"fLaC\x80\0\0\x22\x10\0\x10\0\0\0\0\0\0\0".to_vec();
    // The rate in 20 bits, channels less one in 3, bits a sample less one
    // in 5 and the number of samples in 36.
    let samples = u64::from(44100 * seconds);
    let packed = (44100_u64 << 44) | (1 << 41) | (15 << 36) | samples;
    file.extend(packed.to_be_bytes());
    file.extend([0; 16]);
    file
}

/// The two header pages and one of packets that are not there.
pub(super) fn opus(seconds: u32) -> Vec<u8> {
    let mut head = b"OpusHead\x01\x01\0\0".to_vec();
    head.extend(48000_u32.to_le_bytes());
    head.extend(b"\0\0\0");
    let comments = b"OpusTags\x04\0\0\0test\0\0\0\0";
    let end = u64::from(48000 * seconds);
    [
        ogg_page(2, 0, 0, &head),
        ogg_page(0, 0, 1, comments),
        ogg_page(4, end, 2, &[0; 200]),
    ]
    .concat()
}

fn ogg_page(kind: u8, position: u64, number: u32, packet: &[u8]) -> Vec<u8> {
    let mut page = b"OggS\0".to_vec();
    page.push(kind);
    page.extend(position.to_le_bytes());
    page.extend(1_u32.to_le_bytes());
    page.extend(number.to_le_bytes());
    page.extend([0; 4]);
    page.push(1);
    page.push(u8::try_from(packet.len()).unwrap());
    page.extend(packet);
    let mut sum = 0_u32;
    for byte in &page {
        sum ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            sum = (sum << 1) ^ if sum >> 31 == 1 { 0x04c1_1db7 } else { 0 };
        }
    }
    page[22..26].copy_from_slice(&sum.to_le_bytes());
    page
}

/// One track of AAC, described and empty.
pub(super) fn m4a(seconds: u32) -> Vec<u8> {
    m4a_with(seconds, &[])
}

/// The same with a title and a JPEG for a cover, of a size the tag reader
/// would not write.
pub(super) fn m4a_with_cover(title: &str, cover: &[u8]) -> Vec<u8> {
    let data =
        |kind: u8, content: &[u8]| atom(b"data", &[&[0, 0, 0, kind, 0, 0, 0, 0], content].concat());
    let title = atom(b"\xa9nam", &data(1, title.as_bytes()));
    let words = atom(b"ilst", &[title, atom(b"covr", &data(13, cover))].concat());
    let hdlr = atom(b"hdlr", b"\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0");
    let meta = atom(b"meta", &[&[0; 4][..], &hdlr, &words].concat());
    m4a_with(1, &atom(b"udta", &meta))
}

fn m4a_with(seconds: u32, words: &[u8]) -> Vec<u8> {
    let times = [
        &[0; 12],
        &1000_u32.to_be_bytes()[..],
        &(1000 * seconds).to_be_bytes(),
    ]
    .concat();
    let mvhd = atom(b"mvhd", &[&times[..], &[0; 80]].concat());
    let mdhd = atom(b"mdhd", &[&times[..], &[0; 4]].concat());
    let hdlr = atom(b"hdlr", b"\0\0\0\0\0\0\0\0soun\0\0\0\0\0\0\0\0\0\0\0\0\0");
    let mut sound = vec![0; 6];
    sound.extend(b"\0\x01\0\0\0\0\0\0\0\0\0\x02\0\x10\0\0\0\0\xac\x44\0\0");
    let stsd = atom(
        b"stsd",
        &[b"\0\0\0\0\0\0\0\x01", &atom(b"mp4a", &sound)[..]].concat(),
    );
    let minf = atom(b"minf", &atom(b"stbl", &stsd));
    let mdia = atom(b"mdia", &[mdhd, hdlr, minf].concat());
    // The last letter as a number, or the spell-check takes the format's
    // own word for a mistake.
    let track = atom(b"tra\x6b", &mdia);
    let moov = atom(b"moov", &[&mvhd[..], &track, words].concat());
    [
        atom(b"ftyp", b"M4A \0\0\0\0M4A mp42"),
        moov,
        atom(b"mdat", &[0; 64]),
    ]
    .concat()
}

fn atom(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
    let length = u32::try_from(8 + content.len()).unwrap();
    [&length.to_be_bytes()[..], name, content].concat()
}
