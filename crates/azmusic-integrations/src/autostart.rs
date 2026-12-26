// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Launch at login.
//!
//! A desktop starts, when the user logs in, every application that has a
//! desktop entry in `~/.config/autostart` (the [Autostart specification]).
//! azmusic writes that entry itself and takes it away again, in step with
//! the *Launch at login* setting. The desktop portal has a way to ask for
//! the same thing, which is not used (decided in the roadmap).
//!
//! Like every integration this is a client of the App API: it reads the
//! setting, hears [`Event::SettingsChanged`], and says what went wrong
//! with [`Command::ReportError`].
//!
//! What it promises:
//!
//! - **The entry names the azmusic that is running.** For an AppImage that
//!   is the AppImage's own file, which the user may move or rename, so
//!   the entry is looked at again at every start and written afresh when
//!   it names another place.
//! - **Only a file azmusic wrote is ever changed or removed.** Its entry
//!   carries the line `X-Azmusic-Managed=true` ([`MANAGED_KEY`]). A file
//!   of that name without it, such as the copy of the launcher entry a
//!   desktop's own autostart settings make, is left exactly as it is.
//! - **In an entry of its own the setting wins.** Whatever was edited
//!   into it, `Hidden=true` included, is replaced while the setting is
//!   on.
//! - **The switch does not claim what is not so.** When the entry cannot
//!   be written or removed, the user is told why and the setting is put
//!   back to what is true.
//!
//! The entry passes no option that would tell a start at login from any
//! other: whether the window shows is the *Start hidden in the tray*
//! setting's to say, for every start alike.
//!
//! [Autostart specification]: https://specifications.freedesktop.org/autostart-spec/latest/

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use azmusic_core::{App, Command, Event};
use tokio::sync::broadcast::error::RecvError;

/// The key that marks an entry as one azmusic wrote and may change.
pub const MANAGED_KEY: &str = "X-Azmusic-Managed";

/// The characters the specification reserves in an `Exec` value, less
/// the tab, the newline and the backslash, which [`exec_value`] refuses
/// outright.
const RESERVED: [char; 16] = [
    ' ', '"', '\'', '>', '<', '~', '|', '&', ';', '$', '*', '?', '#', '(', ')', '`',
];

/// What the entry says that the launcher's entry
/// (`packaging/linux/*.desktop`) says too. A test holds the two together.
const GENERIC_NAME: &str = "Music Player";
const COMMENT: &str = "Native desktop client for streaming music";

/// The desktops known to start what is in the autostart folder
/// themselves, as `XDG_CURRENT_DESKTOP` names them, in lower case.
const STARTS_ENTRIES: [&str; 13] = [
    "kde",
    "gnome",
    "unity",
    "xfce",
    "mate",
    "cinnamon",
    "x-cinnamon",
    "lxqt",
    "lxde",
    "budgie",
    "pantheon",
    "deepin",
    "cosmic",
];

/// Whether the desktop named by `current_desktop` (the value of
/// `XDG_CURRENT_DESKTOP`, a list separated by colons) is known to start
/// autostart entries at login by itself.
///
/// The full desktops do. A bare compositor or window manager (Hyprland,
/// Sway, niri, i3) does not: there the entry is only acted on when the
/// session also runs a helper for it, such as uwsm or dex. An unknown or
/// unnamed desktop counts as one of those, so that the interface errs
/// towards saying a helper may be needed.
pub fn desktop_starts_entries(current_desktop: &str) -> bool {
    current_desktop
        .split(':')
        .any(|name| STARTS_ENTRIES.contains(&name.trim().to_ascii_lowercase().as_str()))
}

/// What the entry is called and shows, besides the program it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartOptions {
    /// The application's id: the entry's file name, and its icon.
    pub app_id: String,
    /// The application's name, in plain letters.
    pub name: String,
    /// The window class, which is how a desktop ties the window to the
    /// entry.
    pub wm_class: String,
}

/// Why the entry is not as the setting asks.
#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    /// Neither `XDG_CONFIG_HOME` nor `HOME` says where entries go.
    #[error("there is no home folder to keep the autostart entry in")]
    NoConfigFolder,
    /// The running program's own path could not be found.
    #[error("azmusic cannot tell where its own program is")]
    NoProgram,
    /// The AppImage was moved or removed while it was running, so there
    /// is no file to name: what runs is a mount that goes away.
    #[error(
        "the AppImage azmusic was started from has been moved or removed; \
         start azmusic from where it is now and switch this on again"
    )]
    AppImageGone,
    /// The program's path holds something an `Exec` key cannot.
    #[error("azmusic is at {path}, and an autostart entry cannot name a path with {what} in it")]
    Unnameable {
        /// The path, as well as it can be shown.
        path: String,
        /// What it holds that cannot be written.
        what: &'static str,
    },
    /// The file or its folder could not be read, written or removed.
    #[error("{}: {error}", path.display())]
    File {
        /// What was being read or changed.
        path: PathBuf,
        /// What the system said.
        error: io::Error,
    },
}

/// What bringing the entry in line with the setting did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// It was already as it should be.
    Unchanged,
    /// The entry was written, where there was none.
    Written,
    /// An entry of azmusic's that said something else was replaced.
    Rewritten,
    /// azmusic's entry was removed.
    Removed,
    /// A file azmusic did not write is there, and was left alone.
    Foreign,
}

/// What the task takes from its surroundings, so a test can give it
/// others.
#[derive(Clone)]
struct Place {
    /// The entry's file, or `None` when there is no home folder.
    file: Option<PathBuf>,
    /// Finds the program the entry starts. Asked each time, since what
    /// it reads can change while azmusic runs.
    program: Arc<dyn Fn() -> Result<PathBuf, AutostartError> + Send + Sync>,
}

/// Keeps the desktop's autostart entry in step with the setting, for as
/// long as the application runs: once at start-up, and whenever the
/// setting changes.
///
/// Start it only in the azmusic the user means to have at login: not
/// under `--demo`, and not in an extra instance.
pub async fn run(app: App, options: AutostartOptions) {
    let place = Place {
        file: entry_file(
            &options.app_id,
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        ),
        program: Arc::new(running_program),
    };
    run_in(app, options, place).await;
}

async fn run_in(app: App, options: AutostartOptions, place: Place) {
    let mut events = app.subscribe();
    // What the setting said when the entry was last brought in line with
    // it. Most changes of settings are of another one (the volume, many
    // times a second), and must not send this to the disk.
    let mut settled: Option<bool> = None;
    loop {
        let wanted = app.settings().general.launch_at_login;
        if settled != Some(wanted) {
            let at_start = settled.is_none();
            settled = Some(bring_in_line(&app, &options, &place, wanted, at_start).await);
        }
        loop {
            match events.recv().await {
                Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => break,
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }
}

/// Makes the entry what the setting asks, and returns what the setting
/// says afterwards: `wanted`, or the opposite when that could not be done
/// and the setting was put back.
async fn bring_in_line(
    app: &App,
    options: &AutostartOptions,
    place: &Place,
    wanted: bool,
    at_start: bool,
) -> bool {
    let work = {
        let (options, place) = (options.clone(), place.clone());
        // Reading and writing files blocks, so not on a runtime thread.
        tokio::task::spawn_blocking(move || {
            let file = place.file.as_deref();
            (sync(&options, &place, wanted), file.is_some_and(is_there))
        })
    };
    let Ok((outcome, there)) = work.await else {
        // The runtime is shutting down.
        return wanted;
    };
    let file = place.file.as_deref().unwrap_or(Path::new(""));
    match outcome {
        Ok(Outcome::Unchanged) => {}
        Ok(Outcome::Written) => tracing::info!(file = %file.display(), "launch at login is on"),
        Ok(Outcome::Rewritten) => {
            tracing::info!(file = %file.display(), "the autostart entry was written afresh");
        }
        Ok(Outcome::Removed) => tracing::info!("launch at login is off"),
        Ok(Outcome::Foreign) => {
            tracing::info!(
                file = %file.display(),
                "an autostart entry azmusic did not write is in place, and is left as it is"
            );
            // Switched by the user just now, with a file in the way that
            // azmusic will not touch: they should know that the switch
            // is not what decides.
            if !at_start {
                let message = if wanted {
                    format!(
                        "azmusic did not write the autostart entry at {}, so it is left as \
                         it is, and it decides whether azmusic starts at login.",
                        file.display()
                    )
                } else {
                    format!(
                        "azmusic did not write the autostart entry at {}, so it is left in \
                         place and may still start azmusic at login.",
                        file.display()
                    )
                };
                report(app, message).await;
            }
        }
        Err(error) => {
            tracing::warn!(%error, wanted, "the autostart entry is not as the setting asks");
            let what = if wanted { "on" } else { "off" };
            report(
                app,
                format!("Launch at login could not be switched {what}: {error}."),
            )
            .await;
            // The switch shows the setting, so the setting follows the
            // truth: on while an entry is there, off while none is.
            if there != wanted {
                let mut general = app.settings().general;
                general.launch_at_login = there;
                if let Err(error) = app.dispatch(Command::SetGeneral(general)).await {
                    tracing::warn!(%error, "could not put the setting back");
                }
                return there;
            }
        }
    }
    wanted
}

async fn report(app: &App, message: String) {
    if let Err(error) = app.dispatch(Command::ReportError(message)).await {
        tracing::warn!(%error, "could not tell the user about the autostart entry");
    }
}

/// Whether something is at `file`, whoever wrote it.
fn is_there(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_ok()
}

/// Brings the entry in line with `wanted`. Blocks on the disk.
fn sync(
    options: &AutostartOptions,
    place: &Place,
    wanted: bool,
) -> Result<Outcome, AutostartError> {
    let Some(file) = place.file.as_deref() else {
        // With nowhere for an entry there is none to remove.
        return if wanted {
            Err(AutostartError::NoConfigFolder)
        } else {
            Ok(Outcome::Unchanged)
        };
    };
    let text = if wanted {
        let program = (place.program)()?;
        Some(entry_text(options, &exec_value(&program)?))
    } else {
        None
    };
    apply(file, text.as_deref()).map_err(|error| AutostartError::File {
        path: file.to_owned(),
        error,
    })
}

/// Where the entry goes: `autostart` under `XDG_CONFIG_HOME`, or under
/// `~/.config` when that is unset, empty or not an absolute path, as the
/// base directory specification says.
fn entry_file(app_id: &str, config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let config = config_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            let home = home.map(PathBuf::from).filter(|dir| dir.is_absolute())?;
            Some(home.join(".config"))
        })?;
    Some(config.join("autostart").join(format!("{app_id}.desktop")))
}

/// The program a login should start: this one.
fn running_program() -> Result<PathBuf, AutostartError> {
    program_from(
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

/// The file that starts the azmusic running as `exe`.
///
/// - An AppImage runs from a mount that is gone when it closes, so what
///   is named is the AppImage's file (`APPIMAGE`). As in the updater,
///   that variable only counts when the program really is inside the
///   mount (`APPDIR`): one started from inside some other AppImage, a
///   terminal say, inherits both.
/// - Anything else is named by its own path: `/usr/bin/azmusic` for a
///   package, and the file in the build folder for a development build,
///   which is then what a login starts until an azmusic from somewhere
///   else is run and writes the entry afresh. The full path is used, not
///   the bare name, so it does not depend on the `PATH` a login has.
fn program_from(
    appimage: Option<&OsStr>,
    appdir: Option<&OsStr>,
    exe: Option<&Path>,
) -> Result<PathBuf, AutostartError> {
    let exe = exe.ok_or(AutostartError::NoProgram)?;
    let mounted = appdir.filter(|dir| !dir.is_empty()).is_some_and(|dir| {
        match (exe.canonicalize(), Path::new(dir).canonicalize()) {
            (Ok(exe), Ok(dir)) => exe.starts_with(dir),
            _ => false,
        }
    });
    if mounted {
        return appimage
            .map(PathBuf::from)
            .filter(|file| file.is_absolute() && file.is_file())
            .ok_or(AutostartError::AppImageGone);
    }
    if exe.is_absolute() && exe.is_file() {
        return Ok(exe.to_owned());
    }
    // A program replaced while it runs (a package update) is reported by
    // the kernel under its old name with " (deleted)" after it. The new
    // file at that name is what a login should start.
    exe.to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
        .map(PathBuf::from)
        .filter(|file| file.is_absolute() && file.is_file())
        .ok_or(AutostartError::NoProgram)
}

/// `program` as the value of an `Exec` key.
///
/// By the Desktop Entry specification ("The Exec key"), an argument with
/// a reserved character in it goes between double quotes, inside which
/// `"`, `` ` `` and `$` get a backslash. The value is also a string like
/// any other in the file, where a backslash starts an escape, so each of
/// those backslashes is doubled: a dollar sign is written `\\$`, which
/// is the specification's own example.
///
/// Some paths are refused, since a value that is read differently from
/// how it was meant starts nothing, or something else:
///
/// - **A percent sign or a backslash.** The specification can spell both
///   (`%%`, and four backslashes), but the programs that read these files
///   do not all follow it. Tried in December 2026: GLib 2.90's launcher
///   and systemd 262's generator both look for the program before they
///   turn `%%` back into `%`, find none of that name and drop the entry;
///   and systemd's generator reads four backslashes and an `s` as a
///   space, which is another path.
/// - **An equals sign**, which the specification does not allow in the
///   program's path at all.
/// - **A control character**, such as a newline or a tab, and **bytes
///   that are not UTF-8**, which have no safe spelling.
///
/// The specification asks for ASCII. Other letters are written as they
/// are, which every desktop reads and which home folders need.
fn exec_value(program: &Path) -> Result<String, AutostartError> {
    let unnameable = |what| AutostartError::Unnameable {
        path: program.to_string_lossy().into_owned(),
        what,
    };
    let path = program
        .to_str()
        .ok_or_else(|| unnameable("letters that are not UTF-8"))?;
    for (letter, what) in [
        ('=', "an equals sign"),
        ('%', "a percent sign"),
        ('\\', "a backslash"),
    ] {
        if path.contains(letter) {
            return Err(unnameable(what));
        }
    }
    if path.chars().any(char::is_control) {
        return Err(unnameable("a line break or another control character"));
    }
    if !path.contains(RESERVED) {
        return Ok(path.to_owned());
    }
    let mut value = String::with_capacity(path.len() + 2);
    value.push('"');
    for letter in path.chars() {
        if matches!(letter, '"' | '`' | '$') {
            // One backslash for the quoting, doubled for the string.
            value.push_str("\\\\");
        }
        value.push(letter);
    }
    value.push('"');
    Ok(value)
}

/// The whole entry.
///
/// `StartupNotify` is false where the launcher's entry says true: nobody
/// is waiting for a start at login, and one that stays hidden in the tray
/// would never show the window that ends the waiting.
fn entry_text(options: &AutostartOptions, exec: &str) -> String {
    let AutostartOptions {
        app_id,
        name,
        wm_class,
    } = options;
    format!(
        "# Written by azmusic, which keeps this file in step with its \"Launch at login\"\n\
         # setting: a change made here is overwritten. To stop azmusic starting at login,\n\
         # switch that setting off.\n\
         [Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         GenericName={GENERIC_NAME}\n\
         Comment={COMMENT}\n\
         Exec={exec}\n\
         Icon={app_id}\n\
         Terminal=false\n\
         StartupNotify=false\n\
         StartupWMClass={wm_class}\n\
         X-GNOME-Autostart-enabled=true\n\
         {MANAGED_KEY}=true\n"
    )
}

/// Whether an entry is one azmusic wrote.
fn is_ours(text: &str) -> bool {
    text.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(key, value)| key.trim() == MANAGED_KEY && value.trim() == "true")
    })
}

/// Makes the file at `file` say `text`, or be gone when `text` is `None`,
/// unless what is there is not azmusic's.
fn apply(file: &Path, text: Option<&str>) -> io::Result<Outcome> {
    let existing = match std::fs::symlink_metadata(file) {
        // A file where one of the folders should be: no entry is there
        // either, so there is none to remove, and writing one says what
        // is in the way.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(error) => return Err(error),
        // A link (to the launcher's entry, say) or anything else that is
        // not a plain file was put there by someone else.
        Ok(found) if !found.is_file() => return Ok(Outcome::Foreign),
        Ok(_) => {
            let found = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
            if !is_ours(&found) {
                return Ok(Outcome::Foreign);
            }
            Some(found)
        }
    };
    match (existing, text) {
        (None, None) => Ok(Outcome::Unchanged),
        (Some(found), Some(text)) if found == text => Ok(Outcome::Unchanged),
        (None, Some(text)) => write(file, text).map(|()| Outcome::Written),
        (Some(_), Some(text)) => write(file, text).map(|()| Outcome::Rewritten),
        (Some(_), None) => std::fs::remove_file(file).map(|()| Outcome::Removed),
    }
}

/// Writes the entry in one step: to a file beside it, which then takes
/// its name. A desktop reading the folder meanwhile sees the old entry or
/// the new one, never half of one.
fn write(file: &Path, text: &str) -> io::Result<()> {
    let folder = file
        .parent()
        .ok_or_else(|| io::Error::other("the entry has no folder"))?;
    std::fs::create_dir_all(folder)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    // Not ending in `.desktop`, so no desktop takes it for an entry.
    let partial = folder.join(format!(".{name}.{}.part", std::process::id()));
    let written = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use azmusic_audio::NullEngine;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    const APP_ID: &str = "io.github.azalea224.azmusic";

    fn options() -> AutostartOptions {
        AutostartOptions {
            app_id: APP_ID.into(),
            name: "azmusic".into(),
            wm_class: "azmusic".into(),
        }
    }

    /// A folder for one test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "azmusic-autostart-{name}-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            Self(dir)
        }

        /// Where the entry goes when this folder is the configuration
        /// folder.
        fn entry(&self) -> PathBuf {
            self.0.join("autostart").join(format!("{APP_ID}.desktop"))
        }

        /// A file standing in for a program.
        fn program(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            std::fs::write(&path, b"\x7fELF").expect("written");
            path
        }

        fn place(&self, program: &Path) -> Place {
            let program = program.to_owned();
            Place {
                file: Some(self.entry()),
                program: Arc::new(move || Ok(program.clone())),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn exec(path: &str) -> String {
        exec_value(Path::new(path)).expect("a path that can be named")
    }

    /// Reads an `Exec` value back the way the specification says a
    /// desktop must: string escapes, then quoting, then field codes. The
    /// result is the arguments, or `None` for a value that is not valid.
    fn read_exec(value: &str) -> Option<Vec<String>> {
        // 1. The escapes every string value has.
        let mut plain = String::new();
        let mut letters = value.chars();
        while let Some(letter) = letters.next() {
            if letter != '\\' {
                plain.push(letter);
                continue;
            }
            plain.push(match letters.next()? {
                's' => ' ',
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '\\' => '\\',
                _ => return None,
            });
        }
        // 2. Quoting, which also splits the arguments.
        let mut arguments = Vec::new();
        let mut letters = plain.chars().peekable();
        while let Some(&first) = letters.peek() {
            if first == ' ' {
                letters.next();
                continue;
            }
            let mut argument = String::new();
            if first == '"' {
                letters.next();
                loop {
                    match letters.next()? {
                        '"' => break,
                        '\\' => match letters.next()? {
                            escaped @ ('"' | '`' | '$' | '\\') => argument.push(escaped),
                            _ => return None,
                        },
                        // Left bare inside quotes, a shell would act on
                        // these.
                        '`' | '$' => return None,
                        letter => argument.push(letter),
                    }
                }
                // A quoted argument is a whole one.
                if letters.peek().is_some_and(|next| *next != ' ') {
                    return None;
                }
            } else {
                while let Some(letter) = letters.next_if(|letter| *letter != ' ') {
                    // A reserved character outside quotes.
                    if "\t\n\"'\\><~|&;$*?#()`".contains(letter) {
                        return None;
                    }
                    argument.push(letter);
                }
            }
            arguments.push(argument);
        }
        // 3. Field codes, of which azmusic's entry has none.
        arguments
            .iter()
            .all(|argument| !argument.contains('%'))
            .then_some(arguments)
    }

    #[test]
    fn a_plain_path_is_written_as_it_is() {
        assert_eq!(exec("/usr/bin/azmusic"), "/usr/bin/azmusic");
        assert_eq!(
            exec("/home/zoë/Applications/azmusic-0.9.0-x86_64.AppImage"),
            "/home/zoë/Applications/azmusic-0.9.0-x86_64.AppImage"
        );
        assert_eq!(exec("/opt/a+b,c:d@e/azmusic"), "/opt/a+b,c:d@e/azmusic");
        assert_eq!(exec("/opt/[1]{2}^3!/azmusic"), "/opt/[1]{2}^3!/azmusic");
    }

    #[test]
    fn a_path_with_reserved_characters_is_quoted() {
        assert_eq!(
            exec("/home/me/My Apps/azmusic.AppImage"),
            r#""/home/me/My Apps/azmusic.AppImage""#
        );
        // The three that get a backslash inside quotes, which the string
        // layer then doubles: `\\$` is the specification's own example.
        assert_eq!(exec("/a/$HOME/azmusic"), r#""/a/\\$HOME/azmusic""#);
        assert_eq!(
            exec(r#"/a/say "hi"/azmusic"#),
            r#""/a/say \\"hi\\"/azmusic""#
        );
        assert_eq!(exec("/a/`id`/azmusic"), r#""/a/\\`id\\`/azmusic""#);
        // Reserved, and safe between quotes as they are.
        assert_eq!(
            exec("/a/it's (1) & <2> | ~3; *?#/azmusic"),
            r#""/a/it's (1) & <2> | ~3; *?#/azmusic""#
        );
    }

    #[test]
    fn what_an_entry_cannot_hold_is_refused() {
        let control = "a line break or another control character";
        for (path, what) in [
            ("/a/b=c/azmusic", "an equals sign"),
            ("/a/100%/azmusic", "a percent sign"),
            ("/a/%u/azmusic", "a percent sign"),
            (r"/a/b\c/azmusic", "a backslash"),
            ("/a/two\nlines/azmusic", control),
            ("/a/tab\there/azmusic", control),
        ] {
            match exec_value(Path::new(path)) {
                Err(AutostartError::Unnameable { what: found, .. }) => assert_eq!(found, what),
                other => panic!("{path:?} gave {other:?}"),
            }
        }
        let not_utf8 = Path::new(OsStr::from_bytes(b"/a/\xff/azmusic"));
        assert!(matches!(
            exec_value(not_utf8),
            Err(AutostartError::Unnameable { .. })
        ));
    }

    /// Every character a path may have that is not refused.
    fn writable() -> impl Iterator<Item = char> {
        (' '..='~').filter(|letter| !"=%\\/".contains(*letter))
    }

    #[test]
    fn every_path_reads_back_as_the_one_program_it_names() {
        // Everything writable in one path, then each letter between
        // ordinary ones and at either end of a name.
        let mut paths = vec![
            format!("/{}", writable().collect::<String>()),
            "/$$$$/\"\"\"\"/````".to_owned(),
            "/ leading and trailing ".to_owned(),
            "/dvořák/音楽/azmusic.AppImage".to_owned(),
            "/usr/bin/azmusic".to_owned(),
        ];
        for letter in writable() {
            paths.push(format!("/a{letter}b/{letter}c{letter}"));
        }
        for path in paths {
            let value = exec(&path);
            assert_eq!(
                read_exec(&value),
                Some(vec![path.clone()]),
                "{path:?} was written as {value:?}"
            );
            // One line, and nothing a key-file reader trims.
            assert!(!value.contains('\n'));
            assert_eq!(value.trim(), value);
        }
    }

    #[test]
    fn the_entry_is_a_desktop_entry_for_this_program() {
        let text = entry_text(&options(), &exec("/opt/My Apps/azmusic.AppImage"));
        let keys: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(
            keys,
            [
                "[Desktop Entry]",
                "Type=Application",
                "Name=azmusic",
                "GenericName=Music Player",
                "Comment=Native desktop client for streaming music",
                r#"Exec="/opt/My Apps/azmusic.AppImage""#,
                "Icon=io.github.azalea224.azmusic",
                "Terminal=false",
                "StartupNotify=false",
                "StartupWMClass=azmusic",
                "X-GNOME-Autostart-enabled=true",
                "X-Azmusic-Managed=true",
            ]
        );
        assert!(text.ends_with('\n'));
        assert!(is_ours(&text));
    }

    #[test]
    fn the_entry_agrees_with_the_launchers() {
        let launcher = include_str!("../../../packaging/linux/io.github.azalea224.azmusic.desktop");
        let ours = entry_text(&options(), "azmusic");
        let value = |text: &str, key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(&format!("{key}=")).map(str::to_owned))
        };
        for key in [
            "Type",
            "Name",
            "GenericName",
            "Comment",
            "Icon",
            "Terminal",
            "StartupWMClass",
        ] {
            assert!(value(launcher, key).is_some(), "the launcher has no {key}");
            assert_eq!(value(&ours, key), value(launcher, key), "{key}");
        }
        // The launcher's entry is not taken for one azmusic wrote.
        assert!(!is_ours(launcher));
    }

    #[test]
    fn full_desktops_are_known_to_start_entries_themselves() {
        for desktop in [
            "KDE",
            "GNOME",
            "ubuntu:GNOME",
            "Budgie:GNOME",
            "XFCE",
            "X-Cinnamon",
        ] {
            assert!(desktop_starts_entries(desktop), "{desktop}");
        }
        for desktop in ["Hyprland", "sway", "niri", "i3", "", "sway:wlroots"] {
            assert!(!desktop_starts_entries(desktop), "{desktop}");
        }
    }

    #[test]
    fn the_entry_goes_under_the_configuration_folder() {
        let file = |config: Option<&str>, home: Option<&str>| {
            entry_file(APP_ID, config.map(OsStr::new), home.map(OsStr::new))
        };
        let under = |dir: &str| Some(PathBuf::from(format!("{dir}/autostart/{APP_ID}.desktop")));
        assert_eq!(
            file(Some("/scratch/cfg"), Some("/home/me")),
            under("/scratch/cfg")
        );
        assert_eq!(file(None, Some("/home/me")), under("/home/me/.config"));
        // Empty or relative, it is to be ignored.
        assert_eq!(file(Some(""), Some("/home/me")), under("/home/me/.config"));
        assert_eq!(
            file(Some("relative"), Some("/home/me")),
            under("/home/me/.config")
        );
        assert_eq!(file(None, None), None);
        assert_eq!(file(Some("relative"), Some("")), None);
    }

    #[test]
    fn an_appimage_is_named_by_its_file_and_anything_else_by_itself() {
        let scratch = Scratch::new("program");
        let appimage = scratch.program("Applications/azmusic.AppImage");
        let mounted = scratch.program("mount/usr/bin/azmusic");
        let appdir = scratch.0.join("mount");
        let packaged = scratch.program("usr/bin/azmusic");
        let built = scratch.program("target/debug/azmusic");
        let from = |appimage: Option<&Path>, appdir: Option<&Path>, exe: &Path| {
            program_from(
                appimage.map(Path::as_os_str),
                appdir.map(Path::as_os_str),
                Some(exe),
            )
        };

        // An AppImage: the file the user has, not the mount.
        assert_eq!(
            from(Some(&appimage), Some(&appdir), &mounted).ok(),
            Some(appimage.clone())
        );
        // A package, and a development build: the program itself.
        assert_eq!(from(None, None, &packaged).ok(), Some(packaged.clone()));
        assert_eq!(from(None, None, &built).ok(), Some(built.clone()));
        // Started from inside another program's AppImage, a terminal say,
        // whose variables it inherited.
        assert_eq!(
            from(Some(&appimage), Some(&appdir), &packaged).ok(),
            Some(packaged.clone())
        );

        // The AppImage was moved while it ran: the mount is all that is
        // left, and that must never be written.
        let moved = scratch.0.join("Applications/renamed.AppImage");
        std::fs::rename(&appimage, &moved).expect("moved");
        assert!(matches!(
            from(Some(&appimage), Some(&appdir), &mounted),
            Err(AutostartError::AppImageGone)
        ));
        assert!(matches!(
            from(None, Some(&appdir), &mounted),
            Err(AutostartError::AppImageGone)
        ));

        // Replaced by an update while it ran: the new file of that name.
        let replaced = PathBuf::from(format!("{} (deleted)", packaged.display()));
        assert_eq!(from(None, None, &replaced).ok(), Some(packaged));
        // Removed altogether, or not known.
        let removed = scratch.0.join("gone/azmusic (deleted)");
        assert!(matches!(
            from(None, None, &removed),
            Err(AutostartError::NoProgram)
        ));
        assert!(matches!(
            program_from(None, None, None),
            Err(AutostartError::NoProgram)
        ));
    }

    #[test]
    fn the_entry_is_written_removed_and_follows_an_appimage_that_moved() {
        let scratch = Scratch::new("sync");
        let entry = scratch.entry();
        let first = scratch.program("Applications/azmusic.AppImage");
        let place = scratch.place(&first);

        // Off, and nothing there: nothing is made, not even the folder.
        assert_eq!(
            sync(&options(), &place, false).ok(),
            Some(Outcome::Unchanged)
        );
        assert!(!entry.parent().expect("a folder").exists());

        assert_eq!(sync(&options(), &place, true).ok(), Some(Outcome::Written));
        let text = std::fs::read_to_string(&entry).expect("written");
        assert!(
            text.contains(&format!("\nExec={}\n", first.display())),
            "{text}"
        );
        // Nothing but the entry is left in the folder.
        let left: Vec<_> = std::fs::read_dir(entry.parent().expect("a folder"))
            .expect("readable")
            .flatten()
            .map(|file| file.file_name())
            .collect();
        assert_eq!(left, [entry.file_name().expect("a name")]);

        // The next start finds it right, and writes nothing.
        assert_eq!(
            sync(&options(), &place, true).ok(),
            Some(Outcome::Unchanged)
        );

        // The user moved the AppImage and started it from there.
        let second = scratch.program("Programs/My azmusic.AppImage");
        let place = scratch.place(&second);
        assert_eq!(
            sync(&options(), &place, true).ok(),
            Some(Outcome::Rewritten)
        );
        let text = std::fs::read_to_string(&entry).expect("written");
        assert!(
            text.contains(&format!("\nExec=\"{}\"\n", second.display())),
            "{text}"
        );

        assert_eq!(sync(&options(), &place, false).ok(), Some(Outcome::Removed));
        assert!(!entry.exists());
    }

    #[test]
    fn in_its_own_entry_the_setting_wins_over_an_edit() {
        let scratch = Scratch::new("edited");
        let entry = scratch.entry();
        let place = scratch.place(&scratch.program("azmusic"));
        assert_eq!(sync(&options(), &place, true).ok(), Some(Outcome::Written));
        let written = std::fs::read_to_string(&entry).expect("written");

        std::fs::write(&entry, format!("{written}Hidden=true\n")).expect("edited");
        assert_eq!(
            sync(&options(), &place, true).ok(),
            Some(Outcome::Rewritten)
        );
        assert_eq!(std::fs::read_to_string(&entry).expect("there"), written);
    }

    #[test]
    fn a_file_azmusic_did_not_write_is_left_alone() {
        let scratch = Scratch::new("foreign");
        let entry = scratch.entry();
        let place = scratch.place(&scratch.program("azmusic"));
        std::fs::create_dir_all(entry.parent().expect("a folder")).expect("made");

        // The copy of the launcher's entry a desktop's settings make.
        let theirs = "[Desktop Entry]\nType=Application\nName=azmusic\nExec=azmusic %u\n";
        std::fs::write(&entry, theirs).expect("written");
        for wanted in [true, false] {
            assert_eq!(
                sync(&options(), &place, wanted).ok(),
                Some(Outcome::Foreign)
            );
            assert_eq!(std::fs::read_to_string(&entry).expect("there"), theirs);
        }
        // Saying the opposite of the marker is not the marker.
        std::fs::write(&entry, format!("{theirs}{MANAGED_KEY}=false\n")).expect("written");
        assert_eq!(sync(&options(), &place, false).ok(), Some(Outcome::Foreign));
        assert!(entry.exists());

        // A link, even one to nothing, and even to an entry of ours.
        std::fs::remove_file(&entry).expect("removed");
        let target = scratch.0.join("elsewhere.desktop");
        std::os::unix::fs::symlink(&target, &entry).expect("linked");
        for wanted in [true, false] {
            assert_eq!(
                sync(&options(), &place, wanted).ok(),
                Some(Outcome::Foreign)
            );
            assert!(!target.exists(), "nothing was written through the link");
        }
        std::fs::write(&target, entry_text(&options(), "azmusic")).expect("written");
        assert_eq!(sync(&options(), &place, false).ok(), Some(Outcome::Foreign));
        assert!(target.exists() && entry.is_symlink());
    }

    fn app() -> App {
        App::new(
            [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        )
    }

    async fn switch(app: &App, on: bool) {
        let mut general = app.settings().general;
        general.launch_at_login = on;
        app.dispatch(Command::SetGeneral(general))
            .await
            .expect("the setting changes");
    }

    /// Waits until `done` holds, for as long as a slow machine may need.
    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out waiting until {what}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_entry_follows_the_setting_while_azmusic_runs() {
        let scratch = Scratch::new("run");
        let entry = scratch.entry();
        let place = scratch.place(&scratch.program("azmusic"));
        let app = app();
        let mut events = app.subscribe();
        let task = tokio::spawn(run_in(app.clone(), options(), place));

        // Off at start-up: nothing appears.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!entry.exists());

        switch(&app, true).await;
        until("the entry is written", || entry.is_file()).await;
        // Another setting changing is not a reason to remove it.
        app.dispatch(Command::SetVolume(0.5)).await.expect("works");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(entry.is_file());
        switch(&app, false).await;
        until("the entry is removed", || !entry.exists()).await;

        // Nothing went wrong, so nothing was said.
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }
        assert!(!app.settings().general.launch_at_login);
        task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_entry_found_at_start_up_is_put_right() {
        let scratch = Scratch::new("startup");
        let entry = scratch.entry();
        let old = scratch.place(&scratch.program("old/azmusic.AppImage"));
        assert_eq!(sync(&options(), &old, true).ok(), Some(Outcome::Written));

        // Started from somewhere else, with the setting on.
        let moved = scratch.program("new/azmusic.AppImage");
        let app = app();
        let mut settings = app.settings();
        settings.general.launch_at_login = true;
        app.restore(settings);
        let task = tokio::spawn(run_in(app.clone(), options(), scratch.place(&moved)));
        let names_it = || {
            std::fs::read_to_string(&entry)
                .is_ok_and(|text| text.contains(&format!("\nExec={}\n", moved.display())))
        };
        until("the entry names the new place", names_it).await;
        task.abort();

        // Started with the setting off and an entry left behind.
        let app = self::app();
        let task = tokio::spawn(run_in(app.clone(), options(), scratch.place(&moved)));
        until("the entry is removed", || !entry.exists()).await;
        task.abort();
    }

    /// Waits for the next thing the user is told.
    async fn told(events: &mut tokio::sync::broadcast::Receiver<Event>) -> String {
        let next = async {
            loop {
                if let Ok(Event::Error(message)) = events.recv().await {
                    return message;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), next)
            .await
            .expect("the user is told")
    }

    /// With the setting off there is nothing to do where no entry can
    /// be, and nothing to tell: azmusic said at every start that launch
    /// at login "could not be switched off".
    #[test]
    fn a_file_where_the_folder_should_be_holds_no_entry_to_remove() {
        let scratch = Scratch::new("in-the-way");
        std::fs::write(scratch.0.join("autostart"), b"in the way").expect("written");
        let entry = scratch.0.join("autostart").join("entry.desktop");

        assert!(matches!(apply(&entry, None), Ok(Outcome::Unchanged)));
        assert!(apply(&entry, Some("[Desktop Entry]\n")).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failure_is_told_and_the_switch_goes_back() {
        let scratch = Scratch::new("failure");
        // A file where the folder should be: nothing can be written
        // under it, whoever runs the test.
        std::fs::write(scratch.0.join("autostart"), b"in the way").expect("written");
        let place = scratch.place(&scratch.program("azmusic"));
        let app = app();
        let mut events = app.subscribe();
        let task = tokio::spawn(run_in(app.clone(), options(), place.clone()));

        switch(&app, true).await;
        let message = told(&mut events).await;
        assert!(
            message.starts_with("Launch at login could not be switched on: "),
            "{message}"
        );
        assert!(message.contains("autostart"), "{message}");
        until("the setting is put back", || {
            !app.settings().general.launch_at_login
        })
        .await;

        // Once, not over and over: putting the setting back is not
        // another attempt.
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }
        task.abort();

        // A program that cannot be named, the same way.
        let unnameable = Place {
            file: Some(scratch.0.join("fine").join("entry.desktop")),
            program: Arc::new(|| Ok(PathBuf::from("/a/b=c/azmusic"))),
        };
        let app = self::app();
        let mut events = app.subscribe();
        let task = tokio::spawn(run_in(app.clone(), options(), unnameable.clone()));
        switch(&app, true).await;
        let message = told(&mut events).await;
        assert!(message.contains("an equals sign"), "{message}");
        until("the setting is put back", || {
            !app.settings().general.launch_at_login
        })
        .await;
        assert!(!unnameable.file.expect("a file").exists());
        task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_entry_that_cannot_be_removed_keeps_the_switch_on() {
        let scratch = Scratch::new("stuck");
        let entry = scratch.entry();
        let place = scratch.place(&scratch.program("azmusic"));
        assert_eq!(sync(&options(), &place, true).ok(), Some(Outcome::Written));
        // Nothing can be removed from a folder that may not be written.
        let folder = entry.parent().expect("a folder").to_owned();
        let mode = |mode| std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&folder, mode(0o555)).expect("locked");
        if std::fs::write(folder.join("probe"), b"").is_ok() {
            // Root is not held back by the mode, so there is nothing to
            // test this with.
            let _ = std::fs::remove_file(folder.join("probe"));
            eprintln!("running as root: an entry that cannot be removed is not tested");
            return;
        }

        let app = app();
        let mut settings = app.settings();
        settings.general.launch_at_login = true;
        app.restore(settings);
        let mut events = app.subscribe();
        let task = tokio::spawn(run_in(app.clone(), options(), place));
        tokio::time::sleep(Duration::from_millis(50)).await;

        switch(&app, false).await;
        let message = told(&mut events).await;
        assert!(
            message.starts_with("Launch at login could not be switched off: "),
            "{message}"
        );
        until("the setting is put back", || {
            app.settings().general.launch_at_login
        })
        .await;
        assert!(entry.is_file());
        task.abort();
        // So the scratch folder can be removed.
        std::fs::set_permissions(&folder, mode(0o755)).expect("unlocked");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn switching_over_a_foreign_entry_says_it_stays_as_it_is() {
        let scratch = Scratch::new("foreign-run");
        let entry = scratch.entry();
        std::fs::create_dir_all(entry.parent().expect("a folder")).expect("made");
        let theirs = "[Desktop Entry]\nType=Application\nName=azmusic\nExec=azmusic\n";
        std::fs::write(&entry, theirs).expect("written");

        let app = app();
        let mut events = app.subscribe();
        let place = scratch.place(&scratch.program("azmusic"));
        let task = tokio::spawn(run_in(app.clone(), options(), place));

        // At start-up nothing is said: nobody asked for anything.
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }

        // Switched on, the switch did nothing, and says so: the file may
        // be one that starts nothing (`Hidden=true`, say).
        switch(&app, true).await;
        let message = told(&mut events).await;
        assert!(message.contains("did not write"), "{message}");
        assert!(message.contains("decides whether"), "{message}");
        assert!(app.settings().general.launch_at_login);
        assert_eq!(std::fs::read_to_string(&entry).expect("there"), theirs);

        switch(&app, false).await;
        let message = told(&mut events).await;
        assert!(message.contains("may still start"), "{message}");
        assert_eq!(std::fs::read_to_string(&entry).expect("there"), theirs);
        task.abort();
    }
}
