// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! An add-on's `source.toml`, and where add-ons are looked for.
//!
//! The file says what the source is before its program has ever run: its
//! id and name, what the user agrees to before it is switched on, and as
//! much of what a provider answers without waiting as its author cared to
//! write down. Reading it starts nothing.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use azmusic_model::ProviderId;
use serde::Deserialize;

use crate::links::{is_link_pattern, is_track_pattern, notice, tidied};
use crate::wire::{Description, PROTOCOL};

/// What an add-on's description is called, in the folder it is in.
pub const SOURCE_FILE: &str = "source.toml";

/// The most that is read of a `source.toml`, in bytes. A longer one is
/// not used.
const LONGEST_FILE: u64 = 256 * 1024;

/// The longest name a source may show, in characters.
const LONGEST_NAME: usize = 80;

/// The longest id and the longest version, in bytes.
const LONGEST_WORD: usize = 64;

/// The ids no add-on may have, whatever this run has registered: the
/// sources azmusic brings itself and the core's own. A built-in source
/// that could not be set up leaves its id free in the list [`find`] is
/// handed, and the core's is never in it; an id is also the key a
/// source's sign-in is kept under, so an add-on of one of these ids
/// would be handed another source's.
const RESERVED: [&str; 11] = [
    "ytmusic", "local", "jellyfin", "emby", "subsonic", "lyrion", "radio", "podcasts", "archive",
    "upnp", "offline",
];

/// The folders add-on sources are looked for in from an environment
/// variable, for development: as `PATH` is written.
const FOLDERS_VARIABLE: &str = "AZMUSIC_SOURCES";

/// An add-on source, as its `source.toml` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The provider id.
    pub id: ProviderId,
    /// The name shown in the window.
    pub name: String,
    /// The add-on's own version, as it wrote it.
    pub version: String,
    /// The version of the link it speaks: [`PROTOCOL`].
    pub protocol: u32,
    /// The program to start: a file in [`Manifest::folder`].
    pub program: PathBuf,
    /// What the user agrees to before the source is switched on. `None`
    /// for a source with nothing to agree to.
    pub notice: Option<String>,
    /// What the source is until its program has said so itself.
    pub description: Description,
    /// The folder the add-on is in.
    pub folder: PathBuf,
}

/// Why a `source.toml` cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    /// There is no such file, or it cannot be opened.
    #[error("{SOURCE_FILE} cannot be read: {0}")]
    NotRead(String),
    /// The file is longer than a description has any reason to be.
    #[error("{SOURCE_FILE} is longer than 256 KiB")]
    TooLong,
    /// It is not TOML, or a key it must have is missing or of the wrong
    /// kind.
    #[error("{SOURCE_FILE} is not written as it should be: {0}")]
    NotWritten(String),
    /// The id is not lowercase letters, digits and `-`.
    #[error("the id {0:?} is not one: use lowercase letters, digits and '-'")]
    Id(String),
    /// The id is one of azmusic's own sources'.
    #[error("the id {0:?} is taken by a source azmusic brings itself")]
    Reserved(String),
    /// The name is empty, too long, or has something in it that is not
    /// text.
    #[error("the name is empty, longer than 80 characters or not plain text")]
    Name,
    /// The version is empty, too long, or not plain text.
    #[error("the version is empty, longer than 64 bytes or not plain text")]
    Version,
    /// It speaks a version of the link this azmusic does not.
    #[error("it speaks version {0} of the link, and this azmusic speaks version {PROTOCOL}")]
    Protocol(u32),
    /// The program is named with a folder, or not at all.
    #[error("the program {0:?} is not the name of a file in the add-on's own folder")]
    ProgramName(String),
    /// The program is not there, or is a link or a folder.
    #[error("the program {0:?} is not a file in the add-on's own folder")]
    ProgramMissing(String),
    /// The program is a file that may not be run.
    #[error("the program {0:?} may not be run")]
    ProgramNotRunnable(String),
    /// The pattern of a track's address is none.
    #[error("track_url is not an https address with {{id}} after its host")]
    TrackUrl,
    /// One of the kinds of address is none.
    #[error("the link of host {host:?} and path {path:?} is not one")]
    Link {
        /// The host it names.
        host: String,
        /// The path it names.
        path: String,
    },
}

/// A `source.toml` as it is written.
#[derive(Deserialize)]
struct Written {
    id: String,
    name: String,
    version: String,
    protocol: u32,
    program: String,
    #[serde(default)]
    notice: Option<String>,
    #[serde(flatten)]
    description: Description,
}

/// Whether `text` is words on one line: nothing in it that steers a
/// terminal or breaks a line.
fn is_plain(text: &str) -> bool {
    !text.chars().any(char::is_control)
}

impl Manifest {
    /// Reads the `source.toml` in `folder` and checks it, the program it
    /// names included. Nothing is started.
    pub fn read(folder: &Path) -> Result<Self, ManifestError> {
        let path = folder.join(SOURCE_FILE);
        let not_read = |error: std::io::Error| ManifestError::NotRead(error.kind().to_string());
        // Asked first: opening something that is no file can wait for
        // ever.
        let found = std::fs::metadata(&path).map_err(not_read)?;
        if !found.is_file() {
            return Err(ManifestError::NotRead("it is not a file".into()));
        }
        let mut text = String::new();
        std::fs::File::open(&path)
            .map_err(not_read)?
            .take(LONGEST_FILE + 1)
            .read_to_string(&mut text)
            .map_err(not_read)?;
        if text.len() as u64 > LONGEST_FILE {
            return Err(ManifestError::TooLong);
        }
        Self::parse(&text, folder)
    }

    /// Checks the text of a `source.toml` that is in `folder`, the
    /// program it names included.
    pub fn parse(text: &str, folder: &Path) -> Result<Self, ManifestError> {
        let written: Written = toml::from_str(text)
            .map_err(|error| ManifestError::NotWritten(error.message().to_owned()))?;

        let id = ProviderId::new(written.id.as_str())
            .ok()
            .filter(|id| id.as_str().len() <= LONGEST_WORD)
            .ok_or(ManifestError::Id(written.id))?;
        if RESERVED.contains(&id.as_str()) {
            return Err(ManifestError::Reserved(id.as_str().to_owned()));
        }
        let name = written.name.trim();
        if name.is_empty() || name.chars().count() > LONGEST_NAME || !is_plain(name) {
            return Err(ManifestError::Name);
        }
        let version = written.version.trim();
        if version.is_empty() || version.len() > LONGEST_WORD || !is_plain(version) {
            return Err(ManifestError::Version);
        }
        if written.protocol != PROTOCOL {
            return Err(ManifestError::Protocol(written.protocol));
        }

        let named = written.program;
        if named.is_empty() || named.contains(['/', '\0']) || named == "." || named == ".." {
            return Err(ManifestError::ProgramName(named));
        }
        let program = folder.join(&named);
        // Not through a link: the program is the add-on's own file.
        match std::fs::symlink_metadata(&program) {
            Ok(found) if !found.is_file() => return Err(ManifestError::ProgramMissing(named)),
            Ok(found) if found.permissions().mode() & 0o111 == 0 => {
                return Err(ManifestError::ProgramNotRunnable(named));
            }
            Ok(_) => {}
            Err(_) => return Err(ManifestError::ProgramMissing(named)),
        }

        // What is no pattern is refused here, where its author sees it,
        // and not dropped as it is when a program says it.
        if let Some(pattern) = &written.description.track_url
            && !is_track_pattern(pattern)
        {
            return Err(ManifestError::TrackUrl);
        }
        if let Some(link) = written
            .description
            .links
            .iter()
            .find(|link| !is_link_pattern(link))
        {
            return Err(ManifestError::Link {
                host: link.host.clone(),
                path: link.path.clone(),
            });
        }

        Ok(Self {
            id,
            name: name.to_owned(),
            version: version.to_owned(),
            protocol: written.protocol,
            program,
            notice: written.notice.and_then(notice),
            description: tidied(written.description),
            folder: folder.to_owned(),
        })
    }
}

/// The add-on sources in `folders`: every `<folder>/<name>/source.toml`
/// that can be used. The folders are looked through in the order given,
/// and the first one that has a source of an id wins; within a folder
/// the names go in order. A source whose id is one of `built_in` is
/// passed over, and so is one whose description cannot be used (an id
/// azmusic keeps for itself among them, whether or not it is in
/// `built_in`), which is logged. Nothing is started.
pub fn find(folders: &[PathBuf], built_in: &[ProviderId]) -> Vec<Manifest> {
    let mut found: Vec<Manifest> = Vec::new();
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        let mut inside: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.join(SOURCE_FILE).is_file())
            .collect();
        inside.sort();
        for source in inside {
            match Manifest::read(&source) {
                Ok(manifest) if built_in.contains(&manifest.id) => tracing::debug!(
                    source = %manifest.id,
                    folder = %source.display(),
                    "an add-on source is passed over: azmusic has one of that id built in"
                ),
                Ok(manifest) if found.iter().any(|other| other.id == manifest.id) => {
                    tracing::debug!(
                        source = %manifest.id,
                        folder = %source.display(),
                        "an add-on source is passed over: one of that id was found before it"
                    );
                }
                Ok(manifest) => found.push(manifest),
                Err(error) => tracing::warn!(
                    folder = %source.display(),
                    %error,
                    "an add-on source cannot be used"
                ),
            }
        }
    }
    found
}

/// Where add-on sources are looked for on this desktop, in the order
/// they count: each folder in `AZMUSIC_SOURCES` (for development),
/// `$XDG_DATA_HOME/azmusic/sources` (`~/.local/share` where that is not
/// set), and `lib/azmusic/sources` beside the program's prefix.
///
/// The one place in the crate that reads the environment.
pub fn folders_of_this_desktop() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::env::var_os(FOLDERS_VARIABLE)
        .map(|folders| std::env::split_paths(&folders).collect())
        .unwrap_or_default();
    folders.retain(|folder| folder.is_absolute());

    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| home.map(|home| home.join(".local/share")));
    folders.extend(data.map(|data| data.join("azmusic").join("sources")));

    let beside = std::env::current_exe().ok().and_then(|program| {
        let prefix = program
            .canonicalize()
            .ok()?
            .parent()?
            .parent()?
            .to_path_buf();
        Some(prefix.join("lib").join("azmusic").join("sources"))
    });
    folders.extend(beside);
    folders
}

#[cfg(test)]
mod tests {
    use azmusic_provider::{
        Capabilities, Capability, LibrarySection, Needed, ServerSignIn, SignInMethod,
    };

    use super::*;
    use crate::scratch::Scratch;
    use crate::wire::{LinkKind, LinkPattern};

    /// The least a description can say.
    const LEAST: &str = r#"
        id = "tidal"
        name = "Tidal"
        version = "0.1.0"
        protocol = 1
        program = "azmusic-tidal"
    "#;

    /// A folder with a program in it to name.
    fn add_on() -> Scratch {
        let scratch = Scratch::new();
        scratch.program("azmusic-tidal");
        scratch
    }

    #[test]
    fn the_records_example_is_read() {
        let scratch = add_on();
        let text = r#"
            id = "tidal"                # the provider id
            name = "Tidal"              # shown in the window
            version = "0.1.0"
            protocol = 1
            program = "azmusic-tidal"
            notice = """
            Whole sentences the user agrees to before the source is switched on.
            """

            capabilities = ["search", "library"]
            sign_in_methods = ["pasted_link", "link"]
            track_url = "https://tidal.com/browse/track/{id}"

            [[links]]
            host = "tidal.com"
            path = "/browse/track/"
            kind = "track"
        "#;
        std::fs::write(scratch.path().join(SOURCE_FILE), text).unwrap();
        let manifest = Manifest::read(scratch.path()).expect("it is read");
        assert_eq!(
            manifest,
            Manifest {
                id: ProviderId::new("tidal").unwrap(),
                name: "Tidal".into(),
                version: "0.1.0".into(),
                protocol: 1,
                program: scratch.path().join("azmusic-tidal"),
                notice: Some(
                    "Whole sentences the user agrees to before the source is switched on.".into()
                ),
                description: Description {
                    capabilities: Capabilities::none()
                        .with(Capability::Search)
                        .with(Capability::Library),
                    sign_in_methods: vec![SignInMethod::PastedLink, SignInMethod::Link],
                    save_notice: None,
                    track_url: Some("https://tidal.com/browse/track/{id}".into()),
                    links: vec![LinkPattern {
                        host: "tidal.com".into(),
                        path: "/browse/track/".into(),
                        kind: LinkKind::Track,
                    }],
                    ..Description::default()
                },
                folder: scratch.path().to_owned(),
            }
        );
    }

    #[test]
    fn everything_about_what_the_source_is_may_be_left_out() {
        let scratch = add_on();
        let manifest = Manifest::parse(LEAST, scratch.path()).expect("it is read");
        assert_eq!(manifest.notice, None);
        assert_eq!(manifest.description, Description::default());
        // And a notice of nothing but spaces is none.
        let blank = format!("{LEAST}\nnotice = \"  \\n \"");
        let manifest = Manifest::parse(&blank, scratch.path()).expect("it is read");
        assert_eq!(manifest.notice, None);
        // One keeps its paragraphs, and nothing that steers a terminal.
        let spoilt = format!("{LEAST}\nnotice = \"One.\\n\\nTwo\\u001b[2J.\\r\\n\"");
        let manifest = Manifest::parse(&spoilt, scratch.path()).expect("it is read");
        assert_eq!(manifest.notice.as_deref(), Some("One.\n\nTwo [2J."));
        let long = format!("{LEAST}\nnotice = \"{}\"", "a".repeat(5000));
        let manifest = Manifest::parse(&long, scratch.path()).expect("it is read");
        assert_eq!(
            manifest.notice.map(|words| words.chars().count()),
            Some(4001)
        );
    }

    /// What reading `LEAST` with one line put in place of another says.
    fn with(scratch: &Scratch, from: &str, to: &str) -> Result<Manifest, ManifestError> {
        assert!(LEAST.contains(from), "{from}");
        Manifest::parse(&LEAST.replace(from, to), scratch.path())
    }

    #[test]
    fn an_id_that_is_not_one_is_refused() {
        let scratch = add_on();
        for id in [
            "", "Tidal", "ti dal", "tidal:1", "ti/dal", "ti_dal", "tidäl",
        ] {
            assert_eq!(
                with(&scratch, r#"id = "tidal""#, &format!("id = {id:?}")),
                Err(ManifestError::Id(id.into())),
                "{id:?}"
            );
        }
        let long = "a".repeat(65);
        assert_eq!(
            with(&scratch, r#"id = "tidal""#, &format!("id = {long:?}")),
            Err(ManifestError::Id(long))
        );
    }

    #[test]
    fn an_id_of_azmusics_own_is_refused_whatever_is_registered() {
        let scratch = add_on();
        for id in [
            "ytmusic", "local", "jellyfin", "emby", "subsonic", "lyrion", "radio", "podcasts",
            "archive", "upnp", "offline",
        ] {
            assert_eq!(
                with(&scratch, r#"id = "tidal""#, &format!("id = {id:?}")),
                Err(ManifestError::Reserved(id.into())),
                "{id}"
            );
            // And so it is not found, though nothing of that id is
            // registered in this run.
            let sources = scratch.path().join("sources");
            put(&sources, id, id, "1");
            assert_eq!(find(std::slice::from_ref(&sources), &[]), [], "{id}");
        }
        // The made-up service and Tidal are add-ons.
        for id in ["fake", "tidal", "offline-radio", "locals"] {
            let read = with(&scratch, r#"id = "tidal""#, &format!("id = {id:?}"));
            assert_eq!(read.map(|manifest| manifest.id.to_string()), Ok(id.into()));
        }
    }

    #[test]
    fn a_name_and_a_version_are_words_on_one_line() {
        let scratch = add_on();
        for name in ["", "   ", "Ti\\ndal", "\\u001b[31mTidal"] {
            assert_eq!(
                with(&scratch, r#"name = "Tidal""#, &format!("name = \"{name}\"")),
                Err(ManifestError::Name),
                "{name:?}"
            );
        }
        let long = "a".repeat(81);
        assert_eq!(
            with(&scratch, r#"name = "Tidal""#, &format!("name = {long:?}")),
            Err(ManifestError::Name)
        );
        for version in ["", "1\\n2"] {
            assert_eq!(
                with(
                    &scratch,
                    r#"version = "0.1.0""#,
                    &format!("version = \"{version}\"")
                ),
                Err(ManifestError::Version),
                "{version:?}"
            );
        }
    }

    #[test]
    fn another_version_of_the_link_is_refused() {
        let scratch = add_on();
        for protocol in [0, 2, 99] {
            assert_eq!(
                with(&scratch, "protocol = 1", &format!("protocol = {protocol}")),
                Err(ManifestError::Protocol(protocol))
            );
        }
        assert!(matches!(
            with(&scratch, "protocol = 1", "protocol = \"one\""),
            Err(ManifestError::NotWritten(_))
        ));
        assert!(matches!(
            with(&scratch, "protocol = 1", ""),
            Err(ManifestError::NotWritten(_))
        ));
    }

    #[test]
    fn the_program_is_a_file_of_the_add_ons_own_that_may_be_run() {
        let scratch = add_on();
        let program = |named: &str| {
            with(
                &scratch,
                r#"program = "azmusic-tidal""#,
                &format!("program = {named:?}"),
            )
        };
        for named in [
            "",
            ".",
            "..",
            "/usr/bin/env",
            "../azmusic-tidal",
            "bin/azmusic-tidal",
            "./azmusic-tidal",
        ] {
            assert_eq!(
                program(named),
                Err(ManifestError::ProgramName(named.into())),
                "{named:?}"
            );
        }
        assert_eq!(
            program("not-there"),
            Err(ManifestError::ProgramMissing("not-there".into()))
        );
        std::fs::create_dir(scratch.path().join("a-folder")).unwrap();
        assert_eq!(
            program("a-folder"),
            Err(ManifestError::ProgramMissing("a-folder".into()))
        );
        // A link is not the add-on's own file, wherever it leads.
        std::os::unix::fs::symlink("/usr/bin/env", scratch.path().join("a-link")).unwrap();
        assert_eq!(
            program("a-link"),
            Err(ManifestError::ProgramMissing("a-link".into()))
        );
        std::fs::write(scratch.path().join("a-text"), "not a program").unwrap();
        let mode = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(scratch.path().join("a-text"), mode).unwrap();
        assert_eq!(
            program("a-text"),
            Err(ManifestError::ProgramNotRunnable("a-text".into()))
        );
    }

    #[test]
    fn a_pattern_that_is_none_is_refused() {
        let scratch = add_on();
        for pattern in [
            "https://tidal.com/browse/track/",
            "http://tidal.com/browse/track/{id}",
            "https://{id}/",
        ] {
            let text = format!("{LEAST}\ntrack_url = {pattern:?}");
            assert_eq!(
                Manifest::parse(&text, scratch.path()),
                Err(ManifestError::TrackUrl),
                "{pattern}"
            );
        }
        let text =
            format!("{LEAST}\n[[links]]\nhost = \"Tidal.com\"\npath = \"/t/\"\nkind = \"track\"");
        assert_eq!(
            Manifest::parse(&text, scratch.path()),
            Err(ManifestError::Link {
                host: "Tidal.com".into(),
                path: "/t/".into()
            })
        );
    }

    #[test]
    fn a_file_says_how_its_server_is_signed_in_to_and_what_its_library_has() {
        let scratch = add_on();
        let text = format!(
            "{LEAST}\nsign_in_methods = [\"pick\", \"server\"]\n\
             library_sections = [\"albums\", \"tracks\", \"albums\"]\n\
             categories_name = \" Folders\\u0007 \"\n\
             [server_sign_in]\nuser = \"unused\"\npassword = \"unused\"\npassword_kept = true\n"
        );
        let manifest = Manifest::parse(&text, scratch.path()).expect("it is read");
        assert_eq!(
            manifest.description,
            Description {
                sign_in_methods: vec![SignInMethod::Pick, SignInMethod::Server],
                // A password that is not asked for is not one that is
                // kept, whatever the file says.
                server_sign_in: ServerSignIn {
                    user: Needed::Unused,
                    password: Needed::Unused,
                    password_kept: false,
                },
                library_sections: Some(vec![LibrarySection::Albums, LibrarySection::Tracks]),
                categories_name: Some("Folders".into()),
                ..Description::default()
            }
        );
    }

    #[test]
    fn what_this_azmusic_does_not_know_or_offer_is_passed_over() {
        let scratch = add_on();
        let text = format!(
            "{LEAST}\ncapabilities = [\"search\", \"own_player\", \"teleporting\"]\n\
             sign_in_methods = [\"browser\", \"link\"]\nsomething_new = 3\n\
             [[links]]\nhost = \"a.example\"\npath = \"/v/\"\nkind = \"video\""
        );
        let manifest = Manifest::parse(&text, scratch.path()).expect("it is read");
        assert_eq!(
            manifest.description,
            Description {
                capabilities: Capabilities::none().with(Capability::Search),
                sign_in_methods: vec![SignInMethod::Link],
                ..Description::default()
            }
        );
    }

    #[test]
    fn a_file_that_is_not_there_too_long_or_no_file_is_not_read() {
        let scratch = add_on();
        assert!(matches!(
            Manifest::read(scratch.path()),
            Err(ManifestError::NotRead(_))
        ));
        let file = scratch.path().join(SOURCE_FILE);

        std::fs::create_dir(&file).unwrap();
        assert!(matches!(
            Manifest::read(scratch.path()),
            Err(ManifestError::NotRead(_))
        ));
        std::fs::remove_dir(&file).unwrap();

        // Just short enough, and one byte too long.
        let padded = |length: usize| {
            let mut text = LEAST.to_owned();
            text.push_str("\n#");
            text.push_str(&"a".repeat(length - text.len()));
            text
        };
        std::fs::write(&file, padded(256 * 1024)).unwrap();
        assert!(Manifest::read(scratch.path()).is_ok());
        std::fs::write(&file, padded(256 * 1024 + 1)).unwrap();
        assert_eq!(Manifest::read(scratch.path()), Err(ManifestError::TooLong));

        std::fs::write(&file, "id = [").unwrap();
        assert!(matches!(
            Manifest::read(scratch.path()),
            Err(ManifestError::NotWritten(_))
        ));
        std::fs::write(&file, b"\xff\xfe").unwrap();
        assert!(matches!(
            Manifest::read(scratch.path()),
            Err(ManifestError::NotRead(_))
        ));
    }

    #[test]
    fn the_folders_of_this_desktop_are_whole_paths_that_end_as_the_record_says() {
        let folders = folders_of_this_desktop();
        assert!(folders.iter().all(|folder| folder.is_absolute()));
        // Whatever the environment adds in front, the program's own
        // comes last.
        let last = folders.last().expect("the program is somewhere");
        assert!(last.ends_with("lib/azmusic/sources"), "{last:?}");
    }

    /// An add-on of this id in `folder/name`, whose version says where
    /// it was put.
    fn put(folder: &Path, name: &str, id: &str, version: &str) {
        let source = folder.join(name);
        std::fs::create_dir_all(&source).unwrap();
        Scratch::program_in(&source, "run");
        let text = format!(
            "id = {id:?}\nname = \"A source\"\nversion = {version:?}\nprotocol = 1\n\
             program = \"run\"\n"
        );
        std::fs::write(source.join(SOURCE_FILE), text).unwrap();
    }

    #[test]
    fn the_first_folder_that_has_a_source_wins() {
        let scratch = Scratch::new();
        let (first, second) = (scratch.path().join("first"), scratch.path().join("second"));
        put(&first, "tidal", "tidal", "first");
        put(&second, "tidal-again", "tidal", "second");
        put(&second, "other", "other", "second");
        // Within one folder, the names in order.
        put(&second, "z-other", "other", "second, later");
        // One whose id is built in, one whose id is azmusic's own, one
        // that cannot be read, and things that are no add-on at all.
        put(&first, "built-in", "built-in", "first");
        put(&first, "ytmusic", "ytmusic", "first");
        std::fs::create_dir_all(first.join("broken")).unwrap();
        std::fs::write(first.join("broken").join(SOURCE_FILE), "id = 3").unwrap();
        std::fs::create_dir_all(first.join("empty")).unwrap();
        std::fs::write(first.join("a-file"), "").unwrap();

        let built_in = [ProviderId::new("built-in").unwrap()];
        let missing = scratch.path().join("not-there");
        let found = find(&[missing, first.clone(), second.clone()], &built_in);
        let said: Vec<(&str, &str)> = found
            .iter()
            .map(|manifest| (manifest.id.as_str(), manifest.version.as_str()))
            .collect();
        assert_eq!(said, [("tidal", "first"), ("other", "second")]);
        assert_eq!(found[0].folder, first.join("tidal"));
        assert_eq!(found[0].program, first.join("tidal").join("run"));

        // The other way about, the other one wins.
        let found = find(&[second, first], &built_in);
        let said: Vec<(&str, &str)> = found
            .iter()
            .map(|manifest| (manifest.id.as_str(), manifest.version.as_str()))
            .collect();
        assert_eq!(said, [("other", "second"), ("tidal", "second")]);

        assert_eq!(find(&[], &[]), []);
    }
}
