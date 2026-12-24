// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the updater, against a release server of its own.

use std::collections::HashMap;
use std::sync::Mutex;

use azmusic_audio::NullEngine;
use azmusic_core::Settings;
use azmusic_provider::Provider;
use azmusic_provider::testkit::FakeProvider;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

use super::signature::testing::TestKey;
use super::*;

/// A release as GitHub's API gives it, cut down to a few fields more
/// than are read. `{base}` stands for where its files are.
const RELEASE: &str = r#"{
        "url": "https://api.github.com/repos/Azalea224/azmusic/releases/1",
        "html_url": "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0",
        "id": 1,
        "tag_name": "v0.2.0",
        "name": "azmusic 0.2.0",
        "draft": false,
        "prerelease": false,
        "published_at": "2027-01-10T12:00:00Z",
        "assets": [
            {
                "name": "SHA256SUMS",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": 300,
                "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                "browser_download_url": "{base}/SHA256SUMS"
            },
            {
                "name": "azmusic-0.2.0-aarch64.AppImage",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": {size},
                "digest": null,
                "browser_download_url": "{base}/azmusic-0.2.0-aarch64.AppImage"
            },
            {
                "name": "azmusic-0.2.0-x86_64.AppImage",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": {size},
                "browser_download_url": "{base}/azmusic-0.2.0-x86_64.AppImage"
            },
            {
                "name": "azmusic-0.2.0-x86_64.AppImage.zsync",
                "size": 1200,
                "browser_download_url": "{base}/azmusic-0.2.0-x86_64.AppImage.zsync"
            },
            {
                "name": "azmusic-0.2.0.cdx.json",
                "size": 5000,
                "browser_download_url": "{base}/azmusic-0.2.0.cdx.json"
            }
        ],
        "body": "What changed."
    }"#;

const GITHUB_FILES: &str = "https://github.com/Azalea224/azmusic/releases/download/v0.2.0";

fn release(base: &str, size: usize) -> Release {
    serde_json::from_str(&release_json(base, size)).expect("the fixture is a release")
}

fn release_json(base: &str, size: usize) -> String {
    RELEASE
        .replace("{base}", base)
        .replace("{size}", &size.to_string())
}

/// The same release with a signature among its files.
fn signed_release_json(base: &str, size: usize) -> String {
    let signature = format!(
        r#""assets": [
            {{
                "name": "SHA256SUMS.sig",
                "size": 89,
                "browser_download_url": "{base}/SHA256SUMS.sig"
            }},"#
    );
    let json = release_json(base, size);
    assert!(json.contains(r#""assets": ["#));
    json.replacen(r#""assets": ["#, &signature, 1)
}

fn version(text: &str) -> Version {
    Version::parse(text).expect("a version")
}

/// Something that passes for an AppImage: the ELF magic and filler.
fn new_appimage() -> Vec<u8> {
    let mut bytes = ELF_MAGIC.to_vec();
    bytes.extend((0..200_000u32).map(|n| (n % 251) as u8));
    bytes
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn checksums(appimage: &[u8]) -> String {
    format!(
        "{}  azmusic-0.2.0-aarch64.AppImage\n{}  azmusic-0.2.0-x86_64.AppImage\n{}  azmusic-0.2.0.cdx.json\n",
        "1".repeat(64),
        sha256(appimage),
        "2".repeat(64),
    )
}

#[test]
fn versions_are_compared_as_semantic_versions() {
    let newer = |offered: &str, current: &str| is_newer(&version(offered), &version(current));
    assert!(newer("0.2.0", "0.1.9"));
    assert!(newer("0.10.0", "0.9.0"));
    assert!(newer("1.0.0", "0.99.99"));
    assert!(!newer("0.2.0", "0.2.0"));
    assert!(!newer("0.1.0", "0.2.0"));
    // A pre-release comes before the release it leads up to.
    assert!(newer("0.1.0", "0.1.0-alpha.0"));
    assert!(newer("0.1.0-alpha.1", "0.1.0-alpha.0"));
    assert!(newer("0.1.0-beta.1", "0.1.0-alpha.9"));
    assert!(newer("0.1.0-alpha.10", "0.1.0-alpha.9"));
    assert!(!newer("0.1.0-alpha.0", "0.1.0"));
    assert!(!newer("0.2.0-alpha.0", "0.2.0"));
    // Build metadata says nothing about which is newer.
    assert!(!newer("0.2.0+build.5", "0.2.0"));
    assert!(!newer("0.2.0", "0.2.0+build.5"));
}

#[test]
fn a_tag_is_read_with_or_without_its_v() {
    assert_eq!(version_of_tag("v0.2.0"), Some(version("0.2.0")));
    assert_eq!(version_of_tag("0.2.0"), Some(version("0.2.0")));
    assert_eq!(version_of_tag("v1.0.0-rc.1"), Some(version("1.0.0-rc.1")));
    assert_eq!(version_of_tag("nightly"), None);
    assert_eq!(version_of_tag(""), None);
}

#[test]
fn a_release_offers_the_appimage_for_this_processor() {
    let release = release(GITHUB_FILES, 1234);
    let found = offer(&release, &version("0.1.0-alpha.0"), "x86_64")
        .expect("readable")
        .expect("newer");
    assert_eq!(found.version, "0.2.0");
    assert_eq!(found.name, "azmusic-0.2.0-x86_64.AppImage");
    assert_eq!(
        found.appimage_url,
        format!("{GITHUB_FILES}/azmusic-0.2.0-x86_64.AppImage")
    );
    assert_eq!(found.size, 1234);
    assert_eq!(found.digest, None);
    assert_eq!(found.checksums_url, format!("{GITHUB_FILES}/SHA256SUMS"));
    assert_eq!(
        found.notes_url,
        "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0"
    );

    let found = offer(&release, &version("0.1.0"), "aarch64")
        .expect("readable")
        .expect("newer");
    assert_eq!(found.name, "azmusic-0.2.0-aarch64.AppImage");
}

#[test]
fn a_release_that_is_no_newer_offers_nothing() {
    let release = release(GITHUB_FILES, 1234);
    for current in ["0.2.0", "0.2.1", "0.3.0-alpha.0", "1.0.0"] {
        let offered = offer(&release, &version(current), "x86_64").expect("readable");
        assert_eq!(offered, None, "to {current}");
    }
}

#[test]
fn a_release_missing_what_is_needed_says_so() {
    let current = version("0.1.0");

    let failure =
        offer(&release(GITHUB_FILES, 1), &current, "riscv64").expect_err("no such AppImage");
    assert!(matches!(failure, Failure::NoAppImage { .. }));
    assert_eq!(
        failure.to_string(),
        "Version 0.2.0 has no AppImage for this processor (riscv64)."
    );

    let mut without_sums = release(GITHUB_FILES, 1);
    without_sums.assets.retain(|asset| asset.name != CHECKSUMS);
    let failure = offer(&without_sums, &current, "x86_64").expect_err("no checksums");
    assert!(matches!(failure, Failure::NoChecksums(_)));

    let mut odd_tag = release(GITHUB_FILES, 1);
    odd_tag.tag_name = "nightly".to_owned();
    let failure = offer(&odd_tag, &current, "x86_64").expect_err("not a version");
    assert!(matches!(failure, Failure::Unreadable(_)));
}

#[test]
fn a_notes_page_that_is_not_githubs_is_not_passed_on() {
    let mut release = release(GITHUB_FILES, 1);
    release.html_url = "https://example.org/get-it-here".to_owned();
    let found = offer(&release, &version("0.1.0"), "x86_64")
        .expect("readable")
        .expect("newer");
    assert_eq!(found.notes_url, RELEASES_PAGE);
}

#[test]
fn the_checksum_of_a_file_is_found_by_its_name() {
    let sums = format!(
        "{a}  azmusic-0.2.0-aarch64.AppImage\n{b} *azmusic-0.2.0-x86_64.AppImage\n{c}  azmusic-0.2.0-x86_64.AppImage.zsync\nnot a line\n",
        a = "a".repeat(64),
        b = "B".repeat(64),
        c = "c".repeat(64),
    );
    assert_eq!(
        checksum_for(&sums, "azmusic-0.2.0-aarch64.AppImage"),
        Some("a".repeat(64))
    );
    // The binary marker is not part of the name, and case does not
    // matter in the sum.
    assert_eq!(
        checksum_for(&sums, "azmusic-0.2.0-x86_64.AppImage"),
        Some("b".repeat(64))
    );
    assert_eq!(checksum_for(&sums, "azmusic-0.2.0-riscv64.AppImage"), None);
    // Something too short to be a SHA-256 is not taken for one.
    assert_eq!(
        checksum_for(
            "abc123  azmusic-0.2.0-x86_64.AppImage\n",
            "azmusic-0.2.0-x86_64.AppImage"
        ),
        None
    );
}

#[test]
fn only_github_over_https_is_asked() {
    let source = Source::github();
    let allows = |address: &str| source.allows(&Url::parse(address).expect("an address"));
    assert!(allows(LATEST_RELEASE));
    assert!(allows(
        "https://github.com/Azalea224/azmusic/releases/download/v0.2.0/SHA256SUMS"
    ));
    assert!(allows("https://objects.githubusercontent.com/some/file"));
    assert!(allows(
        "https://release-assets.githubusercontent.com/some/file"
    ));
    assert!(!allows(
        "http://github.com/Azalea224/azmusic/releases/download/v0.2.0/SHA256SUMS"
    ));
    assert!(!allows("https://example.org/azmusic.AppImage"));
    assert!(!allows("https://github.com.example.org/azmusic.AppImage"));
    assert!(!allows("https://notgithubusercontent.com/azmusic.AppImage"));
    assert!(!allows("http://127.0.0.1:8000/azmusic.AppImage"));
    assert!(!allows("file:///tmp/azmusic.AppImage"));
}

#[test]
fn what_an_unfinished_update_left_is_removed() {
    let scratch = Scratch::new("stale");
    let appimage = scratch.old_appimage(0o755);
    let beside = |name: &str| {
        let path = scratch.0.join(name);
        std::fs::write(&path, b"part of a download").expect("written");
    };
    // No process has an id this high, and process 1 is always there.
    beside(".azmusic-0.1.0-x86_64.AppImage.4294967294.part");
    beside(&format!(
        ".azmusic-0.1.0-x86_64.AppImage.{}.part",
        process::id()
    ));
    beside(".azmusic-0.1.0-x86_64.AppImage.1.part");
    // Not this AppImage's, or not named as a download is.
    beside(".another.AppImage.4294967294.part");
    beside(".azmusic-0.1.0-x86_64.AppImage.notes.part");

    remove_stale_partials(&appimage);
    assert_eq!(
        scratch.files(),
        [
            ".another.AppImage.4294967294.part",
            ".azmusic-0.1.0-x86_64.AppImage.1.part",
            ".azmusic-0.1.0-x86_64.AppImage.notes.part",
            "azmusic-0.1.0-x86_64.AppImage",
        ]
    );
}

/// A folder for one test, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azmusic-updater-{name}-{}", process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        Self(dir)
    }

    /// Puts a file standing in for the installed AppImage there.
    fn old_appimage(&self, mode: u32) -> PathBuf {
        let path = self.0.join("azmusic-0.1.0-x86_64.AppImage");
        std::fs::write(&path, b"\x7fELF the old version").expect("written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode set");
        path
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .expect("readable")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_is_not_an_appimage_does_not_update_itself() {
    let scratch = Scratch::new("detect");
    let appimage = scratch.old_appimage(0o755);
    let appdir = scratch.0.join("mount");
    std::fs::create_dir_all(appdir.join("usr/bin")).expect("made");
    let exe = appdir.join("usr/bin/azmusic");
    std::fs::write(&exe, b"").expect("written");
    let elsewhere = scratch.0.join("azmusic");
    std::fs::write(&elsewhere, b"").expect("written");

    let from = |opted_out: Option<&str>, appimage: Option<&Path>, appdir: Option<&Path>, exe| {
        appimage_from(
            opted_out.map(OsStr::new),
            appimage.map(Path::as_os_str),
            appdir.map(Path::as_os_str),
            Some(exe),
        )
    };

    // The real thing: started from the mounted image.
    assert_eq!(
        from(None, Some(&appimage), Some(&appdir), &exe),
        Ok(appimage.clone())
    );
    assert_eq!(
        from(Some("0"), Some(&appimage), Some(&appdir), &exe),
        Ok(appimage.clone())
    );
    assert_eq!(
        from(Some(""), Some(&appimage), Some(&appdir), &exe),
        Ok(appimage.clone())
    );
    // A package, or a build run from the source tree.
    assert!(from(None, None, None, &elsewhere).is_err());
    // Started from inside some other AppImage, a terminal say.
    assert!(from(None, Some(&appimage), Some(&appdir), &elsewhere).is_err());
    assert!(from(None, Some(&appimage), None, &exe).is_err());
    // The file it names has gone, or is a folder.
    let gone = scratch.0.join("gone.AppImage");
    assert!(from(None, Some(&gone), Some(&appdir), &exe).is_err());
    assert!(from(None, Some(&scratch.0), Some(&appdir), &exe).is_err());
    assert!(
        from(
            None,
            Some(Path::new("azmusic.AppImage")),
            Some(&appdir),
            &exe
        )
        .is_err()
    );
    // Switched off.
    assert!(from(Some("1"), Some(&appimage), Some(&appdir), &exe).is_err());
    assert!(from(Some("yes"), Some(&appimage), Some(&appdir), &exe).is_err());
}

#[test]
fn an_appimage_that_cannot_be_written_is_left_alone() {
    let scratch = Scratch::new("replaceable");
    let appimage = scratch.old_appimage(0o755);
    assert!(replaceable(&appimage));
    // Trying leaves nothing behind.
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

    let read_only = scratch.old_appimage(0o555);
    assert!(!replaceable(&read_only));
    assert!(!replaceable(&scratch.0.join("gone.AppImage")));
}

#[test]
fn a_restart_drops_what_the_old_appimage_put_in_the_environment() {
    let appdir = OsStr::new("/tmp/.mount_azmusiAbCdEf");
    let env = [
        ("APPIMAGE", "/home/someone/Applications/azmusic.AppImage"),
        ("APPDIR", "/tmp/.mount_azmusiAbCdEf"),
        ("ARGV0", "./azmusic.AppImage"),
        ("OWD", "/home/someone"),
        (
            "LD_LIBRARY_PATH",
            "/tmp/.mount_azmusiAbCdEf/usr/lib:/opt/lib",
        ),
        ("QT_PLUGIN_PATH", "/tmp/.mount_azmusiAbCdEf/usr/plugins"),
        (
            "QML2_IMPORT_PATH",
            "/tmp/.mount_azmusiAbCdEf/usr/qml:/tmp/.mount_azmusiAbCdEf",
        ),
        (
            "PATH",
            "/tmp/.mount_azmusiAbCdEf/usr/bin:/usr/local/bin:/usr/bin",
        ),
        // Looks alike, but is another folder.
        ("OTHER", "/tmp/.mount_azmusiAbCdEfgh/usr/lib"),
        ("WAYLAND_DISPLAY", "wayland-1"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
        ("AZMUSIC_LOG", "debug"),
        ("EMPTY", ""),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let args = [
        "--demo",
        "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
        "--new-instance",
        "azmusic://open?url=x",
    ]
    .map(OsString::from);

    let command = restart_command(
        Path::new("/home/someone/Applications/azmusic.AppImage"),
        appdir,
        args,
        env,
    );
    assert_eq!(
        command.get_program(),
        "/home/someone/Applications/azmusic.AppImage"
    );
    // Switches stay; a link is not opened a second time.
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["--demo", "--new-instance"]
    );
    let env: HashMap<String, String> = command
        .get_envs()
        .filter_map(|(name, value)| {
            Some((
                name.to_string_lossy().into_owned(),
                value?.to_string_lossy().into_owned(),
            ))
        })
        .collect();
    let mut names: Vec<&str> = env.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "AZMUSIC_LOG",
            "DBUS_SESSION_BUS_ADDRESS",
            "EMPTY",
            "LD_LIBRARY_PATH",
            "OTHER",
            "PATH",
            "WAYLAND_DISPLAY"
        ]
    );
    assert_eq!(env["LD_LIBRARY_PATH"], "/opt/lib");
    assert_eq!(env["PATH"], "/usr/local/bin:/usr/bin");
    assert_eq!(env["OTHER"], "/tmp/.mount_azmusiAbCdEfgh/usr/lib");
    assert_eq!(env["WAYLAND_DISPLAY"], "wayland-1");
}

/// What the stand-in for GitHub answers a path with.
#[derive(Clone)]
struct Answer {
    status: u16,
    body: Vec<u8>,
    /// Say the body is this long and send less, as a connection that
    /// drops does.
    cut_short: bool,
}

impl Answer {
    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            body: body.into(),
            cut_short: false,
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            body: b"{\"message\":\"Not Found\"}".to_vec(),
            cut_short: false,
        }
    }
}

/// A listener on this machine standing in for GitHub.
struct Stand {
    base: String,
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    /// The paths asked for, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// The keys the azmusic that asks has built in: none, unless
    /// [`Stand::trusting`] gave it one.
    keys: Keys,
}

impl Stand {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let answers: Arc<Mutex<HashMap<String, Answer>>> = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        tokio::spawn({
            let answers = answers.clone();
            let asked = asked.clone();
            async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let answers = answers.clone();
                    let asked = asked.clone();
                    tokio::spawn(async move {
                        let mut request = Vec::new();
                        let mut buffer = [0u8; 1024];
                        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                            match stream.read(&mut buffer).await {
                                Ok(0) | Err(_) => return,
                                Ok(read) => request.extend_from_slice(&buffer[..read]),
                            }
                        }
                        let request = String::from_utf8_lossy(&request).into_owned();
                        let path = request.split(' ').nth(1).unwrap_or("/").to_owned();
                        asked.lock().expect("lock").push(path.clone());
                        let answer = answers
                            .lock()
                            .expect("lock")
                            .get(&path)
                            .cloned()
                            .unwrap_or_else(|| Answer::status(404));
                        let head = format!(
                            "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            answer.status,
                            answer.body.len()
                        );
                        let body = if answer.cut_short {
                            &answer.body[..answer.body.len() / 2]
                        } else {
                            &answer.body[..]
                        };
                        let _ = stream.write_all(head.as_bytes()).await;
                        let _ = stream.write_all(body).await;
                        let _ = stream.shutdown().await;
                    });
                }
            }
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            answers,
            asked,
            keys: Keys::from_base64(&[]),
        }
    }

    /// The same stand, asked by an azmusic with `key` built in.
    fn trusting(mut self, key: &TestKey) -> Self {
        self.keys = key.keys();
        self
    }

    /// Publishes version 0.2.0 as [`Stand::publish`] does, with
    /// `signatures` as its `SHA256SUMS.sig`.
    fn publish_signed(&self, appimage: &[u8], checksums: &str, signatures: &str) {
        self.publish(appimage, checksums);
        self.answer(
            "/latest",
            Answer::ok(signed_release_json(&self.base, appimage.len())),
        );
        self.answer("/SHA256SUMS.sig", Answer::ok(signatures));
    }

    fn answer(&self, path: &str, answer: Answer) {
        self.answers
            .lock()
            .expect("lock")
            .insert(path.to_owned(), answer);
    }

    /// Publishes version 0.2.0 with `appimage` as its x86_64 file and
    /// `checksums` as its `SHA256SUMS`.
    fn publish(&self, appimage: &[u8], checksums: &str) {
        self.answer(
            "/latest",
            Answer::ok(release_json(&self.base, appimage.len())),
        );
        self.answer("/SHA256SUMS", Answer::ok(checksums));
        self.answer("/azmusic-0.2.0-x86_64.AppImage", Answer::ok(appimage));
    }

    fn source(&self) -> Source {
        Source {
            latest: format!("{}/latest", self.base),
            local: true,
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("lock").clone()
    }

    /// What a look at this stand finds for a build of 0.1.0.
    async fn found(&self) -> Found {
        let source = self.source();
        let client = source.client().expect("a client");
        look(&client, &source, &version("0.1.0"), "x86_64")
            .await
            .expect("answered")
            .expect("newer")
    }

    /// What an azmusic with this stand's keys makes of that look.
    async fn offered(&self) -> Result<Found, Failure> {
        signed(self.found().await, &self.keys)
    }

    async fn install(&self, found: &Found, appimage: &Path) -> Result<(), Failure> {
        let source = self.source();
        let client = source.client().expect("a client");
        download_and_replace(&client, &source, found, appimage, &self.keys, None).await
    }
}

#[tokio::test]
async fn a_good_download_replaces_the_appimage_and_stays_runnable() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let scratch = Scratch::new("good");
    // Not runnable by others before; at least 0755 after.
    let appimage = scratch.old_appimage(0o700);

    let found = stand.found().await;
    assert_eq!(found.version, "0.2.0");
    stand.install(&found, &appimage).await.expect("updated");

    assert_eq!(std::fs::read(&appimage).expect("readable"), new);
    let mode = std::fs::metadata(&appimage)
        .expect("there")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755);
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
}

#[tokio::test]
async fn a_wider_mode_on_the_old_file_is_kept() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let scratch = Scratch::new("mode");
    let appimage = scratch.old_appimage(0o775);
    stand
        .install(&stand.found().await, &appimage)
        .await
        .expect("updated");
    let mode = std::fs::metadata(&appimage)
        .expect("there")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o775);
}

/// Runs an update that must fail and checks nothing changed.
async fn fails_and_changes_nothing(name: &str, stand: &Stand, found: Found) -> Failure {
    let scratch = Scratch::new(name);
    let appimage = scratch.old_appimage(0o755);
    let failure = stand
        .install(&found, &appimage)
        .await
        .expect_err("must fail");
    assert_eq!(
        std::fs::read(&appimage).expect("readable"),
        b"\x7fELF the old version"
    );
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    assert!(
        failure.to_string().contains("Nothing was changed"),
        "{failure}"
    );
    failure
}

#[tokio::test]
async fn a_download_that_does_not_match_its_checksum_changes_nothing() {
    let stand = Stand::start().await;
    let new = new_appimage();
    let mut damaged = new.clone();
    damaged[1000] ^= 0xff;
    // The checksums are of the file as it should have been.
    stand.publish(&damaged, &checksums(&new));
    let found = stand.found().await;
    let failure = fails_and_changes_nothing("checksum", &stand, found).await;
    assert!(matches!(failure, Failure::Checksum));
}

#[tokio::test]
async fn a_download_cut_short_changes_nothing() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let found = stand.found().await;
    stand.answer(
        "/azmusic-0.2.0-x86_64.AppImage",
        Answer {
            status: 200,
            body: new.clone(),
            cut_short: true,
        },
    );
    let failure = fails_and_changes_nothing("short", &stand, found).await;
    assert!(matches!(
        failure,
        Failure::Incomplete | Failure::Unreachable(_)
    ));
}

#[tokio::test]
async fn a_download_of_the_wrong_size_changes_nothing() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));

    // Shorter than the release says.
    let mut found = stand.found().await;
    found.size += 1;
    let failure = fails_and_changes_nothing("smaller", &stand, found).await;
    assert!(matches!(failure, Failure::Incomplete));

    // Longer: given up on as soon as it is.
    let mut found = stand.found().await;
    found.size -= 1;
    let failure = fails_and_changes_nothing("larger", &stand, found).await;
    assert!(matches!(failure, Failure::Size));

    // Larger than any AppImage is: not even asked for.
    let mut found = stand.found().await;
    found.size = MAX_APPIMAGE + 1;
    let before = stand.asked().len();
    let failure = fails_and_changes_nothing("huge", &stand, found).await;
    assert!(matches!(failure, Failure::Size));
    assert_eq!(stand.asked().len(), before);
}

#[tokio::test]
async fn something_that_is_not_an_appimage_changes_nothing() {
    let stand = Stand::start().await;
    let page = b"<html>Sign in to continue</html>".repeat(100);
    // Even with checksums that match it.
    stand.publish(&page, &checksums(&page));
    let found = stand.found().await;
    let failure = fails_and_changes_nothing("html", &stand, found).await;
    assert!(matches!(failure, Failure::NotAnAppImage));
}

#[tokio::test]
async fn checksums_that_do_not_cover_the_appimage_change_nothing() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(
        &new,
        &format!("{}  azmusic-0.2.0-aarch64.AppImage\n", "1".repeat(64)),
    );
    let found = stand.found().await;
    let failure = fails_and_changes_nothing("uncovered", &stand, found).await;
    assert!(matches!(failure, Failure::NotInChecksums));
    // The AppImage was not even asked for.
    assert!(
        !stand
            .asked()
            .contains(&"/azmusic-0.2.0-x86_64.AppImage".to_owned())
    );

    // And when GitHub's own digest disagrees with the list.
    stand.publish(&new, &checksums(&new));
    let mut found = stand.found().await;
    found.digest = Some("3".repeat(64));
    let failure = fails_and_changes_nothing("digest", &stand, found).await;
    assert!(matches!(failure, Failure::Checksum));
}

#[tokio::test]
async fn a_file_kept_somewhere_else_is_not_fetched() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let mut found = stand.found().await;
    found.appimage_url = "http://localhost:1/azmusic-0.2.0-x86_64.AppImage".to_owned();
    let failure = fails_and_changes_nothing("elsewhere", &stand, found).await;
    assert!(matches!(failure, Failure::Elsewhere));
}

#[tokio::test]
async fn the_real_source_refuses_plain_http() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let found = stand.found().await;
    // The source a release build has, given addresses that are not
    // GitHub's: nothing is asked of them.
    let source = Source::github();
    let client = source.client().expect("a client");
    let scratch = Scratch::new("plain-http");
    let appimage = scratch.old_appimage(0o755);
    let before = stand.asked().len();
    let failure = download_and_replace(
        &client,
        &source,
        &found,
        &appimage,
        &Keys::from_base64(&[]),
        None,
    )
    .await
    .expect_err("refused");
    assert!(matches!(failure, Failure::Elsewhere));
    assert_eq!(stand.asked().len(), before);
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
}

#[tokio::test]
async fn no_release_at_all_is_nothing_newer() {
    let stand = Stand::start().await;
    // Nothing published: every path answers 404, as GitHub does for a
    // repository with no release and for a private one.
    let source = stand.source();
    let client = source.client().expect("a client");
    let found = look(&client, &source, &version("0.1.0"), "x86_64")
        .await
        .expect("not a failure");
    assert_eq!(found, None);
}

#[tokio::test]
async fn being_turned_away_is_a_failure_with_words_for_the_user() {
    let stand = Stand::start().await;
    let source = stand.source();
    let client = source.client().expect("a client");
    for (status, wanted) in [(403, "for now"), (429, "for now"), (500, "(500)")] {
        stand.answer("/latest", Answer::status(status));
        let failure = look(&client, &source, &version("0.1.0"), "x86_64")
            .await
            .expect_err("a failure");
        assert!(failure.to_string().contains(wanted), "{failure}");
    }
    stand.answer("/latest", Answer::ok("<html>not json</html>"));
    let failure = look(&client, &source, &version("0.1.0"), "x86_64")
        .await
        .expect_err("a failure");
    assert!(matches!(failure, Failure::Unreadable(_)));
}

#[tokio::test]
async fn a_signed_release_is_installed_by_a_build_with_the_key() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = checksums(&new);
    stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
    let scratch = Scratch::new("signed");
    let appimage = scratch.old_appimage(0o755);
    let found = stand.offered().await.expect("offered");
    stand.install(&found, &appimage).await.expect("installed");
    assert_eq!(std::fs::read(&appimage).expect("readable"), new);
    // The signature is asked for after the list and before the file.
    assert_eq!(
        stand.asked(),
        [
            "/latest",
            "/SHA256SUMS",
            "/SHA256SUMS.sig",
            "/azmusic-0.2.0-x86_64.AppImage"
        ]
    );
}

#[tokio::test]
async fn a_build_with_no_key_asks_for_no_signature() {
    let stand = Stand::start().await;
    let new = new_appimage();
    let list = checksums(&new);
    // Signed by somebody, which a build with no key cannot judge.
    stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
    let scratch = Scratch::new("no-key");
    let appimage = scratch.old_appimage(0o755);
    let found = stand.offered().await.expect("offered");
    stand.install(&found, &appimage).await.expect("installed");
    assert!(!stand.asked().contains(&"/SHA256SUMS.sig".to_owned()));
}

#[tokio::test]
async fn an_unsigned_release_is_not_offered_to_a_build_with_a_key() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let failure = stand.offered().await.expect_err("refused");
    assert!(matches!(&failure, Failure::NoSignature(version) if version == "0.2.0"));
    assert!(failure.to_string().contains("Nothing was changed"));
    // And were it asked for all the same, nothing would be fetched
    // past the list.
    let found = stand.found().await;
    let failure = fails_and_changes_nothing("unsigned", &stand, found).await;
    assert!(matches!(failure, Failure::NoSignature(_)));
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[tokio::test]
async fn a_release_signed_by_someone_else_changes_nothing() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = checksums(&new);
    stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
    let found = stand.offered().await.expect("it has a signature");
    let failure = fails_and_changes_nothing("other-key", &stand, found).await;
    assert!(matches!(failure, Failure::Signature));
    // The AppImage was never asked for.
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[tokio::test]
async fn a_list_changed_after_it_was_signed_changes_nothing() {
    // Whoever can publish a release can swap the AppImage and write a
    // list that matches it. They cannot sign that list.
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let real = new_appimage();
    let signature = key.sign(checksums(&real).as_bytes());
    let mut theirs = new_appimage();
    theirs.extend_from_slice(b" and something else");
    stand.publish_signed(&theirs, &checksums(&theirs), &signature);
    let found = stand.offered().await.expect("it has a signature");
    let failure = fails_and_changes_nothing("swapped", &stand, found).await;
    assert!(matches!(failure, Failure::Signature));
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[tokio::test]
async fn a_signature_that_cannot_be_fetched_or_read_changes_nothing() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = checksums(&new);
    stand.publish_signed(&new, &list, "");
    let found = stand.offered().await.expect("it has a signature");
    let failure = fails_and_changes_nothing("empty-sig", &stand, found.clone()).await;
    assert!(matches!(failure, Failure::Signature));

    stand.answer("/SHA256SUMS.sig", Answer::status(404));
    let scratch = Scratch::new("no-sig-file");
    let appimage = scratch.old_appimage(0o755);
    let failure = stand
        .install(&found, &appimage)
        .await
        .expect_err("must fail");
    assert!(matches!(failure, Failure::Status(404)));
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

    // Far longer than a signature file is: given up on, not read.
    stand.answer(
        "/SHA256SUMS.sig",
        Answer::ok(vec![b'A'; signature::MAX_SIGNATURE + 1]),
    );
    let scratch = Scratch::new("long-sig");
    let appimage = scratch.old_appimage(0o755);
    let failure = stand
        .install(&found, &appimage)
        .await
        .expect_err("must fail");
    assert!(matches!(failure, Failure::Signature));
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[tokio::test]
async fn a_signed_list_with_a_second_line_for_the_file_changes_nothing() {
    // The list the maintainer was led to sign: the real lines, and in
    // front of them one more for the same file with three spaces in
    // it, which `sha256sum --check --ignore-missing` passes over. The
    // file behind it is swapped in once the signature is made.
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let real = new_appimage();
    let mut theirs = new_appimage();
    theirs.extend_from_slice(b" and something else");
    let list = format!(
        "{}   azmusic-0.2.0-x86_64.AppImage\n{}",
        sha256(&theirs),
        checksums(&real)
    );
    assert_eq!(
        checksum_for(&list, "azmusic-0.2.0-x86_64.AppImage"),
        Some(sha256(&theirs)),
        "a build with no key reads it the old way"
    );
    stand.publish_signed(&theirs, &list, &key.sign(list.as_bytes()));
    let found = stand
        .offered()
        .await
        .expect("signed, and named as it should be");
    let failure = fails_and_changes_nothing("crafted-list", &stand, found).await;
    assert!(matches!(failure, Failure::OddList));
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[tokio::test]
async fn a_signed_list_that_names_a_later_version_too_changes_nothing() {
    // Signed today with a line for a version to come: under that
    // version's tag the same list would vouch for whatever file the
    // line was written for.
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = format!(
        "{}{}  azmusic-9.0.0-x86_64.AppImage\n",
        checksums(&new),
        "3".repeat(64)
    );
    stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
    let found = stand.offered().await.expect("signed");
    let failure = fails_and_changes_nothing("two-versions", &stand, found).await;
    assert!(matches!(failure, Failure::OddList));
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
}

#[test]
fn a_pre_release_is_not_installed_by_a_build_with_a_key() {
    // GitHub's "latest" never names one, so this is somebody marking
    // an old, signed beta as the release to have.
    let key = TestKey::new();
    let json = signed_release_json(GITHUB_FILES, 1000).replace("0.2.0", "0.9.0-beta.1");
    let release: Release = serde_json::from_str(&json).expect("a release");
    let found = offer(&release, &version("0.3.0"), "x86_64")
        .expect("readable")
        .expect("newer");
    assert!(found.exact_name && found.signature_url.is_some());
    let failure = signed(found.clone(), &key.keys()).expect_err("refused");
    assert!(matches!(&failure, Failure::PreRelease(version) if version == "0.9.0-beta.1"));
    assert!(failure.to_string().contains("Nothing was changed"));
    assert!(signed(found, &Keys::from_base64(&[])).is_ok());
}

#[test]
fn an_old_signed_release_under_a_newer_tag_is_refused() {
    // Version 0.2.0's files, signature and all, published again as
    // "0.9.0": the list is signed, and vouches for a file of 0.2.0.
    let key = TestKey::new();
    let json = signed_release_json(GITHUB_FILES, 1000).replace("\"v0.2.0\"", "\"v0.9.0\"");
    let release: Release = serde_json::from_str(&json).expect("a release");
    let found = offer(&release, &version("0.3.0"), "x86_64")
        .expect("readable")
        .expect("it claims to be newer");
    assert_eq!(found.version, "0.9.0");
    assert_eq!(found.name, "azmusic-0.2.0-x86_64.AppImage");
    assert!(!found.exact_name);
    assert!(matches!(
        signed(found.clone(), &key.keys()),
        Err(Failure::NotThisVersion)
    ));
    // A build with no key takes it as it always did.
    assert!(signed(found, &Keys::from_base64(&[])).is_ok());

    // The release as it was first published is named as it should be.
    let release = serde_json::from_str(&signed_release_json(GITHUB_FILES, 1000));
    let release: Release = release.expect("a release");
    let found = offer(&release, &version("0.1.0"), "x86_64")
        .expect("readable")
        .expect("newer");
    assert!(found.exact_name);
    assert!(found.signature_url.is_some());
    assert!(signed(found, &key.keys()).is_ok());
}

#[tokio::test]
async fn a_file_named_for_another_version_is_not_fetched_by_a_build_with_a_key() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = checksums(&new);
    stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
    let mut found = stand.found().await;
    found.exact_name = false;
    let failure = fails_and_changes_nothing("misnamed", &stand, found).await;
    assert!(matches!(failure, Failure::NotThisVersion));
    assert!(!stand.asked().contains(&"/SHA256SUMS.sig".to_owned()));
}

#[tokio::test]
async fn an_unsigned_release_is_refused_through_the_core() {
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let scratch = Scratch::new("unsigned-through-the-core");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, false);
    fx.send(Command::CheckForUpdate).await;
    let seen = fx
        .until(|state| {
            matches!(
                state,
                UpdateState::Failed(_) | UpdateState::Available { .. }
            )
        })
        .await;
    let Some(UpdateState::Failed(said)) = seen.last() else {
        panic!("an unsigned release was offered: {seen:?}");
    };
    assert!(said.contains("not signed"), "{said}");
    // Nothing to install, so asking does nothing.
    fx.send(Command::InstallUpdate).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(stand.asked(), ["/latest"]);
    assert_eq!(
        std::fs::read(&appimage).expect("readable"),
        b"\x7fELF the old version"
    );
}

#[tokio::test]
async fn a_release_signed_by_someone_else_fails_through_the_core() {
    // The whole way: the task's own keys are the ones the install
    // goes by, not only the look's.
    let key = TestKey::new();
    let stand = Stand::start().await.trusting(&key);
    let new = new_appimage();
    let list = checksums(&new);
    stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
    let scratch = Scratch::new("other-key-through-the-core");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, false);
    fx.send(Command::CheckForUpdate).await;
    let seen = fx
        .until(|state| {
            matches!(
                state,
                UpdateState::Failed(_) | UpdateState::Available { .. }
            )
        })
        .await;
    assert!(
        matches!(seen.last(), Some(UpdateState::Available { .. })),
        "it has a signature, so it is offered: {seen:?}"
    );
    fx.send(Command::InstallUpdate).await;
    let seen = fx
        .until(|state| matches!(state, UpdateState::Failed(_) | UpdateState::Ready { .. }))
        .await;
    let Some(UpdateState::Failed(said)) = seen.last() else {
        panic!("a release signed by another key was installed: {seen:?}");
    };
    assert!(said.contains("signature is not azmusic's"), "{said}");
    assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    assert_eq!(
        std::fs::read(&appimage).expect("readable"),
        b"\x7fELF the old version"
    );
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
}

/// A core with the fake provider, and an updater on it that takes
/// `appimage` for the installed one and `stand` for GitHub.
struct Fixture {
    app: App,
    updater: Updater,
    events: broadcast::Receiver<Event>,
}

impl Fixture {
    fn new(appimage: Option<&Path>, stand: &Stand, check_for_updates: bool) -> Self {
        Self::with_delay(
            appimage,
            stand,
            check_for_updates,
            Duration::from_millis(20),
        )
    }

    fn with_delay(
        appimage: Option<&Path>,
        stand: &Stand,
        check_for_updates: bool,
        start_delay: Duration,
    ) -> Self {
        let app = App::new(
            [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let mut settings = Settings::default();
        settings.general.check_for_updates = check_for_updates;
        app.restore(settings);
        let events = app.subscribe();
        let updater = spawn_with(
            &Handle::current(),
            app.clone(),
            Setup {
                appimage: appimage.map(Path::to_owned),
                source: stand.source(),
                current: version("0.1.0"),
                arch: "x86_64".to_owned(),
                start_delay,
                keys: stand.keys.clone(),
            },
        );
        Self {
            app,
            updater,
            events,
        }
    }

    /// Waits until the core says the update has got to a state that
    /// `wanted` accepts, and returns every state on the way there.
    async fn until(&mut self, wanted: impl Fn(&UpdateState) -> bool) -> Vec<UpdateState> {
        let mut seen = vec![self.app.update()];
        let waiting = async {
            while !wanted(seen.last().expect("one at least")) {
                match self.events.recv().await {
                    // The state is read after the event, so two
                    // events may show the same later state.
                    Ok(Event::UpdateChanged) | Err(RecvError::Lagged(_)) => {
                        let now = self.app.update();
                        if seen.last() != Some(&now) {
                            seen.push(now);
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => panic!("the core went away"),
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(20), waiting)
            .await
            .is_err()
        {
            panic!("never got there; saw {seen:?}");
        }
        seen
    }

    async fn send(&self, command: Command) {
        self.app.dispatch(command).await.expect("accepted");
    }
}

#[tokio::test]
async fn an_update_is_found_fetched_and_made_ready_through_the_core() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let scratch = Scratch::new("through-the-core");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, true);
    assert!(fx.updater.supported());

    // The look at start-up finds it, and fetches nothing.
    let seen = fx
        .until(|state| matches!(state, UpdateState::Available { .. }))
        .await;
    assert_eq!(
        seen.last(),
        Some(&UpdateState::Available {
            version: "0.2.0".to_owned(),
            notes_url: "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0".to_owned(),
        })
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(stand.asked(), ["/latest"]);
    assert_eq!(
        std::fs::read(&appimage).expect("readable"),
        b"\x7fELF the old version"
    );

    // The user asks for it.
    fx.send(Command::InstallUpdate).await;
    let seen = fx
        .until(|state| matches!(state, UpdateState::Ready { .. } | UpdateState::Failed(_)))
        .await;
    assert_eq!(
        seen.last(),
        Some(&UpdateState::Ready {
            version: "0.2.0".to_owned()
        })
    );
    // Progress only ever grows, stays within bounds, and is not reported
    // for every piece that arrives.
    let progress: Vec<f32> = seen
        .iter()
        .filter_map(|state| match state {
            UpdateState::Downloading { version, progress } if version == "0.2.0" => Some(*progress),
            _ => None,
        })
        .collect();
    assert!(
        progress.windows(2).all(|pair| pair[0] < pair[1]),
        "{progress:?}"
    );
    assert!(progress.iter().all(|at| (0.0..=1.0).contains(at)));
    assert!(progress.len() <= 101);
    assert_eq!(std::fs::read(&appimage).expect("readable"), new);
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

    // Asking again, or looking again, does not disturb what is ready.
    let asked = stand.asked().len();
    fx.send(Command::InstallUpdate).await;
    fx.send(Command::CheckForUpdate).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(stand.asked().len(), asked);
    assert!(matches!(fx.app.update(), UpdateState::Ready { .. }));

    // And the restart the user then asks for is remembered.
    assert!(!fx.updater.restart_requested());
    fx.send(Command::Restart).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(fx.updater.restart_requested());
}

#[tokio::test]
async fn the_look_at_start_up_respects_the_setting() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let scratch = Scratch::new("setting");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, false);

    fx.until(|state| *state == UpdateState::Idle { checked: false })
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(stand.asked(), Vec::<String>::new());
    assert_eq!(fx.app.update(), UpdateState::Idle { checked: false });

    // Asking by hand still looks.
    fx.send(Command::CheckForUpdate).await;
    let seen = fx
        .until(|state| matches!(state, UpdateState::Available { .. }))
        .await;
    assert!(seen.contains(&UpdateState::Checking));
    assert_eq!(stand.asked(), ["/latest"]);
}

#[tokio::test]
async fn the_setting_is_read_when_the_look_is_due() {
    let stand = Stand::start().await;
    let scratch = Scratch::new("setting-late");
    let appimage = scratch.old_appimage(0o755);
    let fx = Fixture::with_delay(Some(&appimage), &stand, true, Duration::from_millis(200));
    // Switched off before the look was due.
    let mut general = fx.app.settings().general;
    general.check_for_updates = false;
    fx.send(Command::SetGeneral(general)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stand.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn a_failed_look_is_quiet_at_start_up_and_told_when_asked_for() {
    let stand = Stand::start().await;
    stand.answer("/latest", Answer::status(403));
    let scratch = Scratch::new("quiet");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, true);

    // At start-up: looked, failed, and back to having nothing to say.
    let seen = fx.until(|state| *state == UpdateState::Checking).await;
    assert!(
        !seen
            .iter()
            .any(|state| matches!(state, UpdateState::Failed(_)))
    );
    let seen = fx
        .until(|state| *state == UpdateState::Idle { checked: false })
        .await;
    assert!(
        !seen
            .iter()
            .any(|state| matches!(state, UpdateState::Failed(_)))
    );

    // Asked for: the user is told.
    fx.send(Command::CheckForUpdate).await;
    let seen = fx
        .until(|state| matches!(state, UpdateState::Failed(_)))
        .await;
    let Some(UpdateState::Failed(words)) = seen.last() else {
        panic!("no failure in {seen:?}");
    };
    assert!(words.contains("Try again"), "{words}");

    // Asking to install with nothing found does nothing.
    let asked = stand.asked().len();
    fx.send(Command::InstallUpdate).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(stand.asked().len(), asked);
    assert!(matches!(fx.app.update(), UpdateState::Failed(_)));
}

#[tokio::test]
async fn nothing_newer_is_said_once_someone_has_looked() {
    let stand = Stand::start().await;
    let scratch = Scratch::new("nothing-newer");
    let appimage = scratch.old_appimage(0o755);
    // No release published at all.
    let mut fx = Fixture::new(Some(&appimage), &stand, true);
    fx.until(|state| *state == UpdateState::Idle { checked: true })
        .await;
}

#[tokio::test]
async fn a_failed_update_through_the_core_says_so_and_changes_nothing() {
    let stand = Stand::start().await;
    let new = new_appimage();
    let mut damaged = new.clone();
    damaged[7] ^= 1;
    stand.publish(&damaged, &checksums(&new));
    let scratch = Scratch::new("failed-through-the-core");
    let appimage = scratch.old_appimage(0o755);
    let mut fx = Fixture::new(Some(&appimage), &stand, true);
    fx.until(|state| matches!(state, UpdateState::Available { .. }))
        .await;
    fx.send(Command::InstallUpdate).await;
    let seen = fx
        .until(|state| matches!(state, UpdateState::Ready { .. } | UpdateState::Failed(_)))
        .await;
    assert!(
        matches!(seen.last(), Some(UpdateState::Failed(_))),
        "{seen:?}"
    );
    assert_eq!(
        std::fs::read(&appimage).expect("readable"),
        b"\x7fELF the old version"
    );
    assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
}

#[tokio::test]
async fn what_is_not_an_appimage_never_asks_anything() {
    let stand = Stand::start().await;
    let new = new_appimage();
    stand.publish(&new, &checksums(&new));
    let fx = Fixture::new(None, &stand, true);
    assert!(!fx.updater.supported());

    tokio::time::sleep(Duration::from_millis(150)).await;
    fx.send(Command::CheckForUpdate).await;
    fx.send(Command::InstallUpdate).await;
    fx.send(Command::Restart).await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    assert_eq!(fx.app.update(), UpdateState::Unsupported);
    assert_eq!(stand.asked(), Vec::<String>::new());
    assert!(!fx.updater.restart_requested());
}
