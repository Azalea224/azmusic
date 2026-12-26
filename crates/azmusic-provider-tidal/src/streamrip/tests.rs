// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving with stand-ins for streamrip, which were written from its source
//! like the rest and have never been compared with the program itself.

use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::sync::{Arc, Mutex};

use azmusic_model::{Artwork, LikeStatus, Track, TrackId};
use azmusic_provider::{Capability, MemorySecrets, Provider, SecretStore};

use super::*;
use crate::{PROVIDER_ID, TidalProvider};

/// Longer than any stand-in takes that is not meant to hang.
const AMPLE: Duration = Duration::from_secs(60);
/// Long enough for a stand-in to have started what it starts.
const SHORT: Duration = Duration::from_secs(2);

/// What the stand-ins have of an account.
const SECRET: &str = "a-made-up-token-of-nobody";
const SIGNED_IN: &str = "[tidal]\nquality = 3\naccess_token = \"a-made-up-token-of-nobody\"\n\
     [misc]\nversion = \"2.2.0\"\n";

/// A song as streamrip leaves it by default, with its cover.
const SONG: &str = "mkdir \"$folder/Low Tide - Harbour\"\n\
     printf fLaC-song > \"$folder/Low Tide - Harbour/01. Title.flac\"\n\
     printf '\\377\\330\\377\\340 made up' > \"$folder/Low Tide - Harbour/cover.jpg\"\n";

/// A folder with a stand-in and its configuration in it, and another to
/// save into. Gone when dropped.
struct Place(PathBuf);

impl Place {
    fn new(test: &str, script: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("azmusic-streamrip-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("saved")).unwrap();
        let program = concat!(env!("CARGO_MANIFEST_DIR"), "/src/streamrip/tests/rip");
        std::os::unix::fs::symlink(program, dir.join("rip")).unwrap();
        std::fs::write(dir.join("script"), script).unwrap();
        std::fs::write(dir.join("config.toml"), SIGNED_IN).unwrap();
        Self(dir)
    }

    fn streamrip(&self, time: Duration) -> Streamrip {
        Streamrip::only(&self.0, &self.0.join("config.toml"), time)
    }

    fn target(&self) -> SaveTarget {
        SaveTarget::new(self.0.join("saved"), "abc-1").unwrap()
    }

    async fn save(&self) -> Result<SavedFile> {
        self.save_at(AudioQuality::default()).await
    }

    async fn save_at(&self, quality: AudioQuality) -> Result<SavedFile> {
        let options = ResolveOptions {
            quality,
            ..ResolveOptions::default()
        };
        self.streamrip(AMPLE)
            .save("101", &self.target(), &options)
            .await
    }

    /// Why nothing was saved, once it is sure that nothing is left.
    async fn refusal(&self) -> String {
        let error = self.save().await.unwrap_err();
        assert_eq!(self.saved(), Vec::<String>::new(), "{error}");
        error.to_string()
    }

    /// What is in the folder that is saved into.
    fn saved(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.0.join("saved"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The lines of a file the stand-in wrote beside itself.
    fn wrote(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.0.join(name)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Waits until the stand-in has written a file.
    async fn written(&self, name: &str) {
        for _ in 0..1000 {
            if self.wrote(name).len() == 2 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the stand-in never wrote {name}");
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts something that goes on for ever, and writes down its number and
/// the stand-in's own.
const HANG: &str = "printf half > \"$folder/01. Title.flac\"\n\
     sleep 600 &\n\
     printf '%s\\n' $$ $! > \"$here/numbers.new\"\n\
     mv \"$here/numbers.new\" \"$here/numbers\"\n\
     wait\n";

/// Whether a program is still running. One that has ended and that its
/// parent has not asked about is not.
fn runs(number: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{number}/stat")).unwrap_or_default();
    let state = stat.rsplit_once(") ").map(|(_, rest)| rest);
    state.is_some_and(|state| !state.starts_with(['Z', 'X']))
}

fn track(id: &str) -> Track {
    Track {
        id: id.parse::<TrackId>().unwrap(),
        title: "Title".to_owned(),
        artists: Vec::new(),
        album: None,
        duration: None,
        artwork: Artwork::default(),
        explicit: false,
        like: LikeStatus::default(),
    }
}

#[test]
fn the_command_line_names_one_track_and_nothing_of_the_account() {
    let place = Place::new("args", "");
    let streamrip = place.streamrip(AMPLE);
    let config = place.0.join("config.toml");
    for (quality, level) in [
        (AudioQuality::Low, "0"),
        (AudioQuality::Normal, "1"),
        (AudioQuality::High, "2"),
    ] {
        let args = streamrip.args("101", Path::new("/music/abc.part/songs"), quality);
        let expected: [&OsStr; 13] = [
            "--config-path".as_ref(),
            config.as_ref(),
            "--folder".as_ref(),
            "/music/abc.part/songs".as_ref(),
            "--quality".as_ref(),
            level.as_ref(),
            "--no-db".as_ref(),
            "--no-progress".as_ref(),
            "id".as_ref(),
            "--".as_ref(),
            "tidal".as_ref(),
            "track".as_ref(),
            "101".as_ref(),
        ];
        assert_eq!(args, expected);
    }
}

#[tokio::test]
async fn a_song_and_its_cover_end_where_they_were_asked_for() {
    let place = Place::new("song", SONG);
    let target = place.target();
    // A run that was killed left this, and the song was saved before.
    std::fs::create_dir_all(target.scratch().join("songs/old")).unwrap();
    std::fs::write(target.scratch().join("songs/old/old.flac"), "old").unwrap();
    std::fs::write(target.audio("flac").unwrap(), "old").unwrap();

    let saved = place.save().await.unwrap();
    assert_eq!(saved.audio, target.audio("flac").unwrap());
    assert_eq!(saved.cover, target.cover("jpg"));
    assert_eq!(std::fs::read(&saved.audio).unwrap(), b"fLaC-song");
    assert_eq!(place.saved(), ["abc-1.cover.jpg", "abc-1.flac"]);

    let songs = target.scratch().join("songs");
    let asked = place.wrote("asked");
    assert!(asked.contains(&songs.to_string_lossy().into_owned()));
    assert_eq!(asked.last().unwrap(), "101");
    // What it writes on the way goes where it is removed as well.
    let around = place.wrote("around");
    assert!(Path::new(&around[0]).starts_with(target.scratch()));
    assert!(Path::new(&around[1]).starts_with(target.scratch()));
}

#[tokio::test]
async fn the_song_is_found_however_it_is_kept_and_named() {
    // As with none of the folders, and converted.
    let flat = Place::new("flat", "printf x > \"$folder/01. Title.OPUS\"");
    let saved = flat.save().await.unwrap();
    assert_eq!(saved.audio, flat.target().audio("opus").unwrap());
    assert_eq!(saved.cover, None);
    assert_eq!(flat.saved(), ["abc-1.opus"]);

    // As a hostile title might have it: a line end, an option, quotes,
    // and bytes that are no text.
    let name = OsStr::from_bytes(b"-rf \n$(x) \"';..\\ \xff.flac");
    let hostile = Place::new("hostile", "cp \"$here\"/names/* \"$folder/\"");
    std::fs::create_dir(hostile.0.join("names")).unwrap();
    std::fs::write(hostile.0.join("names").join(name), "song").unwrap();
    let saved = hostile.save().await.unwrap();
    assert_eq!(saved.audio, hostile.target().audio("flac").unwrap());
    assert_eq!(hostile.saved(), ["abc-1.flac"]);
}

#[tokio::test]
async fn only_files_of_its_own_are_taken() {
    let place = Place::new(
        "links",
        "printf secret > \"$here/outside\"\n\
         ln -s \"$here/outside\" \"$folder/01. Title.flac\"\n",
    );
    assert_eq!(place.refusal().await, NOTHING_LEFT);

    // A cover that is no picture, and one that is a link to one.
    for (test, cover) in [
        ("no-picture", "printf '<html>' > \"$folder/cover.jpg\""),
        (
            "link-picture",
            "printf '\\377\\330\\377' > \"$here/p\"; ln -s \"$here/p\" \"$folder/cover.jpg\"",
        ),
    ] {
        let script = format!("printf song > \"$folder/01. Title.m4a\"\n{cover}\n");
        let place = Place::new(test, &script);
        assert_eq!(place.save().await.unwrap().cover, None);
        assert_eq!(place.saved(), ["abc-1.m4a"]);
    }
}

/// What streamrip 2.2.0 prints, and does, when Tidal answers for a
/// lossless song in the form it cannot read: a line, then the song one
/// step down, and an end as if all were well.
const STEPS_DOWN: &str = "echo \"[12:00:00] WARNING  Failed to get manifest for 101. Retrying \
     with lower quality.            tidal.py:169\"\n\
     printf aac-song > \"$folder/01. Title.m4a\"\n";

#[tokio::test]
async fn a_song_that_came_at_less_than_lossless_is_kept_and_said_to_be() {
    // Asked for without loss, and streamrip stepped down.
    let lowered = Place::new("lowered", STEPS_DOWN);
    let saved = lowered.save_at(AudioQuality::High).await.unwrap();
    assert_eq!(saved.audio, lowered.target().audio("m4a").unwrap());
    assert_eq!(saved.note.as_deref(), Some(STEPPED_DOWN));
    assert_eq!(lowered.saved(), ["abc-1.m4a"]);

    // The line is broken wherever there is room for no more, and is on
    // either of its outputs.
    let broken = Place::new(
        "lowered-broken",
        "echo \"WARNING  Failed to get manifest for 101. Retrying\n          with   lower\n \
         quality.\" >&2\nprintf aac-song > \"$folder/01. Title.m4a\"\n",
    );
    let saved = broken.save_at(AudioQuality::High).await.unwrap();
    assert_eq!(saved.note.as_deref(), Some(STEPPED_DOWN));

    // Stepped down and then made a FLAC file of, which it can be set to
    // do: the name of the file proves nothing.
    let converted = Place::new(
        "lowered-converted",
        "echo \"Failed to get manifest for 101. Retrying with lower quality.\"\n\
         printf flac-of-aac > \"$folder/01. Title.flac\"\n",
    );
    let saved = converted.save_at(AudioQuality::High).await.unwrap();
    assert_eq!(saved.note.as_deref(), Some(STEPPED_DOWN));

    // No word of a step down, and no FLAC file either.
    let other = Place::new("not-flac", "printf song > \"$folder/01. Title.m4a\"");
    let saved = other.save_at(AudioQuality::High).await.unwrap();
    assert_eq!(saved.note.as_deref(), Some(NOT_LOSSLESS));

    // What was asked for.
    let lossless = Place::new("lossless", SONG);
    let saved = lossless.save_at(AudioQuality::High).await.unwrap();
    assert_eq!(saved.note, None);

    // Below High an AAC file is what was asked for, and a step down from
    // there is nothing the user chose against.
    for (test, quality) in [("normal", AudioQuality::Normal), ("low", AudioQuality::Low)] {
        let place = Place::new(test, STEPS_DOWN);
        let saved = place.save_at(quality).await.unwrap();
        assert_eq!(saved.note, None, "{quality:?}");
        assert_eq!(place.saved(), ["abc-1.m4a"]);
    }
}

#[test]
fn what_is_said_of_a_saved_song_is_azmusics_own_words() {
    // Whole sentences, which the core puts after one of its own, and
    // nothing in them that streamrip printed.
    for note in [STEPPED_DOWN, NOT_LOSSLESS] {
        assert!(note.starts_with("It was asked for without loss"), "{note}");
        assert!(note.ends_with('.'), "{note}");
        assert!(!note.contains("101"), "{note}");
    }
}

#[tokio::test]
async fn anything_but_one_song_is_a_failure() {
    let nothing = Place::new("nothing", "printf x > \"$folder/cover.jpg\"");
    assert_eq!(nothing.refusal().await, NOTHING_LEFT);
    let empty = Place::new("empty", ": > \"$folder/01. Title.flac\"");
    assert_eq!(empty.refusal().await, NOTHING_LEFT);
    let two = Place::new(
        "two",
        "printf a > \"$folder/01. A.flac\"; printf b > \"$folder/02. B.m4a\"",
    );
    assert_eq!(two.refusal().await, SEVERAL_LEFT);
}

#[tokio::test]
async fn what_it_says_becomes_a_sentence() {
    let song = "printf half > \"$folder/01. Title.flac\"\n";
    let unreachable = ProviderError::Network(UNREACHABLE.to_owned()).to_string();
    let not_given = ProviderError::Unplayable(NOT_GIVEN.to_owned()).to_string();
    for (test, script, expected) in [
        // It ends well and leaves what it had of the song.
        (
            "half",
            format!(
                "{song}echo \"[12:00:00] ERROR    Persistent error\n   downloading \
                 track 'Title', skipping: x\""
            ),
            INCOMPLETE,
        ),
        (
            "refused",
            "echo '│ raise Exception(\"Refresh failed\") │' >&2\n\
             echo 'Exception: Refresh failed' >&2; exit 1"
                .to_owned(),
            NO_LONGER_SIGNED_IN,
        ),
        // The words of another error, in the lines around this one.
        (
            "offline",
            "echo '│ raise Exception(f\"Login failed {resp}\") │' >&2\n\
             echo 'ClientConnectorError: Cannot connect to host api.tidal.com' >&2; exit 1"
                .to_owned(),
            unreachable.as_str(),
        ),
        (
            "region",
            "echo 'ERROR Cannot stream track (tm) (101) on tidal'".to_owned(),
            not_given.as_str(),
        ),
        (
            "old",
            "echo \"Error: No such option '--no-db'.\" >&2; exit 2".to_owned(),
            OTHER_VERSION,
        ),
        (
            "full",
            format!("{song}echo 'OSError: [Errno 28] No space left on device' >&2; exit 1"),
            FULL,
        ),
        ("unknown", format!("{song}exit 1"), FAILED),
    ] {
        let place = Place::new(test, &script);
        assert_eq!(place.refusal().await, expected, "{test}");
    }

    // Having missed Tidal once is no failure when the second try went well.
    let twice = format!("{song}echo 'Error downloading track, retrying: Cannot connect to host'");
    let place = Place::new("twice", &twice);
    assert!(place.save().await.is_ok());
}

#[tokio::test]
async fn however_much_it_says_it_is_heard_to_the_end() {
    let script = "i=0; while [ $i -lt 3000 ]; do\n\
         echo 'INFO    a line of no interest, which is one of a great many'; i=$((i+1)); done\n\
         printf half > \"$folder/01. Title.flac\"\n\
         echo 'ERROR Persistent error downloading track'\n";
    let place = Place::new("much", script);
    assert_eq!(place.refusal().await, INCOMPLETE);
}

#[tokio::test]
async fn a_streamrip_that_is_missing_or_does_not_start_is_said_so() {
    let place = Place::new("missing", SONG);
    std::fs::remove_file(place.0.join("rip")).unwrap();
    assert_eq!(place.refusal().await, MISSING);
    // As pipx leaves one when Python has moved on.
    let program = place.0.join("rip");
    let left = "#!/nowhere/python\nfrom streamrip.rip import rip\nrip()\n";
    std::fs::write(&program, left).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&program, mode).unwrap();
    assert_eq!(place.refusal().await, BROKEN);
}

#[tokio::test]
async fn without_a_sign_in_of_its_own_it_is_not_started() {
    let place = Place::new("signed-out", SONG);
    let config = place.0.join("config.toml");
    std::fs::write(&config, "[tidal]\naccess_token = \"\"\n").unwrap();
    assert_eq!(place.refusal().await, NOT_SIGNED_IN);
    std::fs::remove_file(&config).unwrap();
    assert_eq!(place.refusal().await, NOT_SIGNED_IN);
    assert!(place.wrote("asked").is_empty(), "it was not started");

    // What cannot be read is left to streamrip.
    for unreadable in [
        "access_token = ",
        "[qobuz]\n",
        "[tidal]\naccess_token = 5\n",
    ] {
        std::fs::write(&config, unreadable).unwrap();
        assert_eq!(is_signed_in(&config), None, "{unreadable}");
    }
    assert!(place.save().await.is_ok());
}

#[tokio::test]
async fn one_that_asks_to_sign_in_all_the_same_is_ended_at_once() {
    let script = format!(
        "echo 'Go to https://link.example/ABCDE to log into\nTidal within 5 minutes.'\n{HANG}"
    );
    let place = Place::new("asks", &script);
    let began = Instant::now();
    assert_eq!(place.refusal().await, NOT_SIGNED_IN);
    assert!(began.elapsed() < AMPLE / 2, "it was not waited for");
}

#[tokio::test]
async fn one_that_hangs_is_ended_with_all_it_started() {
    let place = Place::new("hangs", HANG);
    let options = ResolveOptions::default();
    let error = place
        .streamrip(SHORT)
        .save("101", &place.target(), &options)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), TOO_SLOW);
    assert_eq!(place.saved(), Vec::<String>::new());
    let numbers = place.wrote("numbers");
    assert_eq!(numbers.len(), 2, "it had started");
    for number in numbers {
        assert!(!runs(&number), "{number} still runs");
    }
}

#[tokio::test]
async fn giving_up_on_a_save_ends_it_and_leaves_nothing() {
    let place = Place::new("dropped", HANG);
    tokio::select! {
        saved = place.save() => panic!("it never ends, and gave {saved:?}"),
        () = place.written("numbers") => {}
    }
    // At once: whoever dropped it may look right away.
    assert_eq!(place.saved(), Vec::<String>::new());
    for number in place.wrote("numbers") {
        assert!(!runs(&number), "{number} still runs");
    }
}

#[tokio::test]
async fn only_a_track_of_tidals_is_saved() {
    let place = Place::new("ids", SONG);
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecrets::new());
    // Neither an application nor anything to play with is needed.
    let mut provider = TidalProvider::new(None, secrets);
    // Saving is offered only where the program is.
    provider.saves = Streamrip::only("/nowhere".as_ref(), "/nowhere".as_ref(), AMPLE);
    assert!(!provider.capabilities().has(Capability::Saving));
    provider.saves = place.streamrip(AMPLE);
    assert!(provider.capabilities().has(Capability::Saving));
    assert!(!provider.capabilities().has(Capability::OwnPlayer));
    let needed = provider.requirements().await;
    assert!(needed.iter().all(|one| !one.name.contains("streamrip")));

    let (target, options) = (place.target(), ResolveOptions::default());
    for id in ["tidal:abc", "tidal:-1", "tidal:1a", "ytmusic:101"] {
        let refused = provider.save(&track(id), &target, &options).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{id}: {refused:?}"
        );
    }
    for number in ["", "1 2", "--help", "١"] {
        let refused = place.streamrip(AMPLE).save(number, &target, &options).await;
        assert!(matches!(refused, Err(ProviderError::NotFound(_))));
    }
    assert!(place.wrote("asked").is_empty(), "it was not started");

    let id = format!("{PROVIDER_ID}:101");
    let saved = provider.save(&track(&id), &target, &options).await.unwrap();
    assert!(target.holds(&saved.audio));
}

/// Everything that is logged while the tests run.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nothing_it_prints_is_shown_or_logged() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // For every thread, and so for every test running beside this one:
    // tracing settles per place in the code whether anyone listens.
    tracing::subscriber::set_global_default(subscriber).expect("the only one");

    let mut shown = Vec::new();
    let says =
        format!("echo 'access_token={SECRET}'; echo 'https://tidal.example/?token={SECRET}' >&2\n");
    for (test, end) in [
        ("leak-fails", "exit 1"),
        ("leak-refused", "echo 'Exception: Login failed'; exit 1"),
        ("leak-half", "echo 'Persistent error downloading track'"),
        ("leak-song", SONG),
    ] {
        let place = Place::new(test, &format!("{says}{end}\n"));
        shown.push(format!("{:?}", place.save().await));
        shown.push(format!("{:?}", place.streamrip(AMPLE)));
    }
    // Its configuration cannot be read just where the token is.
    let place = Place::new("leak-config", "exit 1");
    let broken = format!("[tidal]\naccess_token = \"{SECRET}\nx\n");
    std::fs::write(place.0.join("config.toml"), broken).unwrap();
    shown.push(format!("{:?}", place.save().await));

    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(logged.contains("a song was not saved"), "it does log");
    for text in shown.iter().chain([&logged]) {
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("tidal.example"), "{text}");
    }
}

#[tokio::test]
async fn another_program_called_rip_is_not_taken_for_streamrip() {
    let place = Place::new("namesake", SONG);
    assert!(place.streamrip(AMPLE).installed());
    // A program of the same name that is something else: one that
    // removes files is called this too.
    std::fs::remove_file(place.0.join("rip")).unwrap();
    let namesake = "#!/bin/sh\nprintf run > \"$(dirname \"$0\")/asked\"\n";
    std::fs::write(place.0.join("rip"), namesake).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(place.0.join("rip"), mode).unwrap();

    assert!(!place.streamrip(AMPLE).installed());
    let refusal = place.refusal().await;
    assert!(refusal.contains("streamrip"), "{refusal}");
    // It was not started.
    assert!(!place.0.join("asked").exists());
}
