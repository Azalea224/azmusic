// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests that run a real plugin in the host.
//!
//! The plugin is `tests/guest`, a small crate of its own that does what
//! its `on-ui-action` is told and answers in the overlay slot. It is built
//! here, by running cargo for `wasm32-wasip2`, the first time a test needs
//! it. Where that target is not installed these tests pass without
//! testing anything and say so; with `AZMUSIC_REQUIRE_PLUGINS=1` they fail
//! instead, which is what CI sets.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use azmusic_audio::{AudioEvent, NullEngine};
use azmusic_core::{App, Command, PluginInfo, PluginSlot, PluginWidget, Settings};
use azmusic_model::Track;
use azmusic_provider::Provider;
use azmusic_provider::testkit::FakeProvider;

use crate::{PluginDirs, PluginHost};

/// A folder of its own for one test, removed afterwards.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "azmusic-plugin-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a scratch folder can be made");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn dirs(&self) -> PluginDirs {
        PluginDirs {
            bundled: vec![self.0.join("bundled")],
            user: self.0.join("user"),
            state: self.0.join("state"),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The built test plugin, or `None` where it cannot be built.
fn guest() -> Option<&'static Path> {
    static GUEST: OnceLock<Option<PathBuf>> = OnceLock::new();
    GUEST.get_or_init(build_guest).as_deref()
}

fn build_guest() -> Option<PathBuf> {
    const TARGET: &str = "wasm32-wasip2";
    let required = std::env::var_os("AZMUSIC_REQUIRE_PLUGINS").is_some_and(|v| v == "1");

    // The target is installed when its library folder is there; this asks
    // the compiler itself, so it holds with or without rustup.
    let installed = Process::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--print", "target-libdir", "--target", TARGET])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| Path::new(String::from_utf8_lossy(&output.stdout).trim()).is_dir());
    if !installed {
        assert!(
            !required,
            "AZMUSIC_REQUIRE_PLUGINS=1 but the {TARGET} target is not installed \
             (rustup target add {TARGET})"
        );
        // Written straight to stderr: the test harness keeps what a passing
        // test prints to itself, and this has to be seen.
        let _ = writeln!(
            std::io::stderr().lock(),
            "SKIPPED: the {TARGET} target is not installed, so the plugin host's tests ran no \
             plugin. Install it with `rustup target add {TARGET}`; set AZMUSIC_REQUIRE_PLUGINS=1 \
             to make this a failure."
        );
        return None;
    }

    // Built in the target directory the test itself was built in, which is
    // the folder above the test program that cargo marked as a cache.
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/guest");
    let target_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.ancestors()
                .find(|folder| folder.join("CACHEDIR.TAG").is_file())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("plugin-test-guest");
    // Cargo does nothing when the plugin is up to date, and takes a lock,
    // so two test programs at once are fine.
    let output = Process::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["build", "--release", "--locked", "--target", TARGET])
        .arg("--manifest-path")
        .arg(source.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        // Flags meant for the host's own build do not suit this target.
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .output()
        .expect("cargo can be run");
    assert!(
        output.status.success(),
        "building the test plugin failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = target_dir
        .join(TARGET)
        .join("release/azmusic_test_guest.wasm");
    assert!(wasm.is_file(), "cargo left no {}", wasm.display());
    Some(wasm)
}

/// What a manifest asks for, in a test.
#[derive(Clone, Copy, Default)]
struct Asks {
    player: bool,
    control: bool,
    lyrics: bool,
    network: &'static [&'static str],
}

fn manifest(id: &str, asks: Asks) -> String {
    format!(
        "id = \"{id}\"\nname = \"Plugin {id}\"\nversion = \"0.1.0\"\ndescription = \"For tests.\"\n\
         kind = \"background\"\napi = \"0.1\"\n\n[permissions]\nplayer = {}\nplayer_control = {}\n\
         service_lyrics = {}\nnetwork = {:?}\n",
        asks.player, asks.control, asks.lyrics, asks.network
    )
}

/// An application with the fake provider, a plugin host, and somewhere for
/// both to keep things.
struct Fixture {
    app: App,
    tracks: Vec<Track>,
    scratch: Scratch,
    dirs: PluginDirs,
    host: Option<PluginHost>,
}

impl Fixture {
    fn new() -> Self {
        let provider = FakeProvider::new();
        let tracks = provider.tracks().to_vec();
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let scratch = Scratch::new();
        let dirs = scratch.dirs();
        Self {
            app,
            tracks,
            scratch,
            dirs,
            host: None,
        }
    }

    /// Puts the test plugin in the user's folder under `id`.
    fn install(&self, wasm: &Path, id: &str, asks: Asks) {
        let folder = self.dirs.user.join(id);
        std::fs::create_dir_all(&folder).expect("the plugin's folder is made");
        std::fs::write(folder.join("plugin.toml"), manifest(id, asks)).expect("written");
        std::fs::copy(wasm, folder.join("plugin.wasm")).expect("copied");
    }

    fn start(&mut self) {
        self.host = Some(PluginHost::start(self.app.clone(), self.dirs.clone()));
    }

    /// Starts the host with a short limit on how long a call may take.
    fn start_impatient(&mut self, call_limit: Duration) {
        self.host = Some(PluginHost::start_with(
            self.app.clone(),
            self.dirs.clone(),
            call_limit,
        ));
    }

    fn host(&self) -> &PluginHost {
        self.host.as_ref().expect("the host was started")
    }

    async fn send(&self, command: Command) {
        self.app.dispatch(command).await.expect("command succeeds");
    }

    fn info(&self, id: &str) -> Option<PluginInfo> {
        self.app
            .plugins()
            .into_iter()
            .find(|plugin| plugin.id == id)
    }

    /// Waits until the host has told the core of `id` and `ready` holds
    /// for it.
    async fn wait_info(
        &self,
        id: &str,
        what: &str,
        ready: impl Fn(&PluginInfo) -> bool,
    ) -> PluginInfo {
        eventually(what, || self.info(id).filter(|info| ready(info))).await
    }

    /// Switches a plugin on, as the user would, and waits for it to run.
    async fn enable(&self, id: &str) {
        self.wait_info(id, "the plugin to be listed", |_| true)
            .await;
        self.send(Command::SetPluginEnabled {
            id: id.into(),
            enabled: true,
        })
        .await;
        self.wait_info(id, "the plugin to run", |info| info.running)
            .await;
    }

    async fn disable(&self, id: &str) {
        self.send(Command::SetPluginEnabled {
            id: id.into(),
            enabled: false,
        })
        .await;
        self.wait_info(id, "the plugin to stop", |info| !info.running)
            .await;
    }

    fn widgets(&self, id: &str, slot: PluginSlot) -> Vec<PluginWidget> {
        self.app
            .plugin_widgets(slot)
            .into_iter()
            .find(|(plugin, _)| plugin == id)
            .map(|(_, widgets)| widgets)
            .unwrap_or_default()
    }

    /// The first line of text a plugin shows in a slot.
    fn text(&self, id: &str, slot: PluginSlot) -> Option<String> {
        self.widgets(id, slot)
            .into_iter()
            .find_map(|widget| match widget {
                PluginWidget::Text(text) => Some(text),
                _ => None,
            })
    }

    async fn act(&self, id: &str, widget: &str, value: &str) {
        self.send(Command::PluginAction {
            plugin: id.into(),
            widget: widget.into(),
            value: Some(value.into()),
        })
        .await;
    }

    /// Tells the plugin to do something that takes a while, and waits until
    /// it is in the middle of it. What it was only told may still be behind
    /// its `start`, which writes to a disk that can take a second; and a
    /// plugin that is switched off is not told what is still to come.
    async fn begin(&self, id: &str, widget: &str, value: &str) {
        self.act(id, widget, value).await;
        let begun = format!("{widget}:begun");
        eventually("the plugin to begin", || {
            (self.text(id, PluginSlot::Overlay)? == begun).then_some(())
        })
        .await;
    }

    /// Tells the plugin to do something and waits for the answer it shows
    /// in the overlay, which starts with the name of what it did.
    async fn ask(&self, id: &str, widget: &str, value: &str) -> String {
        self.act(id, widget, value).await;
        let prefix = format!("{widget}:");
        let answer = eventually("the plugin's answer", || {
            self.text(id, PluginSlot::Overlay)
                .filter(|text| text.starts_with(&prefix))
        })
        .await;
        // So that the next question's answer is not mistaken for this one.
        self.act(id, "ping", "").await;
        eventually("the overlay to be cleared", || {
            (self.text(id, PluginSlot::Overlay)? == "pong:").then_some(())
        })
        .await;
        answer[prefix.len()..].to_owned()
    }

    fn stored(&self, id: &str) -> String {
        std::fs::read_to_string(self.dirs.state.join(id).join("storage.json")).unwrap_or_default()
    }
}

/// Waits for `look` to find something, for as long as a slow machine
/// compiling a plugin in a debug build may need.
async fn eventually<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    for _ in 0..6000 {
        if let Some(found) = look() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited a minute for {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_starts_renders_hears_an_action_and_stops() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "tester", Asks::default());
    fx.start();

    let listed = fx
        .wait_info("tester", "the plugin to be listed", |_| true)
        .await;
    assert_eq!(listed.name, "Plugin tester");
    assert_eq!(listed.version, "0.1.0");
    assert_eq!(listed.description, "For tests.");
    assert!(!listed.first_party && !listed.enabled && !listed.running);
    assert!(listed.permissions.is_empty() && listed.error.is_none());

    fx.enable("tester").await;
    let shown = eventually("what start renders", || {
        Some(fx.widgets("tester", PluginSlot::Sidebar)).filter(|widgets| !widgets.is_empty())
    })
    .await;
    assert_eq!(
        shown,
        [
            PluginWidget::Text("starts=1".into()),
            PluginWidget::Button {
                id: "ping".into(),
                label: "Ping".into(),
                icon: None
            },
            PluginWidget::Toggle {
                id: "switch".into(),
                label: "A switch".into(),
                on: true
            },
            PluginWidget::Slider {
                id: "level".into(),
                label: "A level".into(),
                min: 0.0,
                max: 10.0,
                value: 4.0
            },
            PluginWidget::Lines {
                items: vec!["one".into(), "two".into()],
                highlighted: Some(1),
                starts_ms: vec![0, 1500],
            },
        ]
    );

    fx.act("tester", "ping", "hello").await;
    eventually("the answer to an action", || {
        (fx.text("tester", PluginSlot::Overlay)? == "pong:hello").then_some(())
    })
    .await;
    // An action for a plugin that is not there goes nowhere.
    fx.act("nobody", "ping", "x").await;

    fx.disable("tester").await;
    assert!(fx.widgets("tester", PluginSlot::Sidebar).is_empty());
    assert!(fx.widgets("tester", PluginSlot::Overlay).is_empty());
    eventually("stop to be called", || {
        fx.stored("tester")
            .contains("\"stopped\": \"yes\"")
            .then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_outlives_the_plugin_and_has_a_limit() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "keeper", Asks::default());
    fx.start();
    fx.enable("keeper").await;

    assert_eq!(fx.ask("keeper", "get", "colour").await, "<none>");
    fx.ask("keeper", "set", "colour=blue").await;
    fx.ask("keeper", "set", "passing=through").await;
    fx.ask("keeper", "remove", "passing").await;
    fx.disable("keeper").await;

    fx.enable("keeper").await;
    eventually("the second start", || {
        (fx.text("keeper", PluginSlot::Sidebar)? == "starts=2").then_some(())
    })
    .await;
    assert_eq!(fx.ask("keeper", "get", "colour").await, "blue");
    assert_eq!(fx.ask("keeper", "get", "passing").await, "<none>");

    // Twenty pieces of 60 kB do not fit in 256 KiB: the first few are kept
    // and the rest refused, without the plugin being stopped for it.
    fx.ask("keeper", "fill", "").await;
    assert_ne!(fx.ask("keeper", "get", "fill0").await, "<none>");
    assert_eq!(fx.ask("keeper", "get", "fill19").await, "<none>");
    assert!(fx.stored("keeper").len() < 300 * 1024);
    assert!(fx.info("keeper").is_some_and(|info| info.running));

    // Each plugin has a store of its own.
    assert!(!fx.dirs.state.join("tester").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_player_is_shown_only_to_a_plugin_allowed_to_see_it() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let reader = Asks {
        player: true,
        ..Asks::default()
    };
    fx.install(wasm, "reader", reader);
    fx.install(wasm, "blind", Asks::default());
    fx.start();
    fx.enable("reader").await;
    fx.enable("blind").await;
    assert_eq!(fx.info("reader").expect("listed").permissions, ["player"]);

    let track = fx.tracks[0].clone();
    fx.send(Command::SetVolume(0.5)).await;
    fx.send(Command::PlayTracks {
        tracks: vec![track.clone()],
        start: 0,
    })
    .await;

    // Asked outright: one is told, the other hears of an empty player.
    let told = fx.ask("reader", "state", "").await;
    assert!(told.contains(&format!("|{}|0.50", track.title)), "{told}");
    assert!(!told.starts_with("stopped"), "{told}");
    assert_eq!(fx.ask("blind", "state", "").await, "stopped|-|1.00");

    // And as it changes: one hears, the other does not.
    eventually("on-player-changed", || {
        fx.text("reader", PluginSlot::PlayerBar)
            .filter(|text| text.starts_with("player:") && text.contains(&track.title))
    })
    .await;
    fx.send(Command::SetVolume(0.25)).await;
    eventually("the new volume", || {
        fx.text("reader", PluginSlot::PlayerBar)
            .filter(|text| text.ends_with("|0.25"))
    })
    .await;
    assert!(fx.widgets("blind", PluginSlot::PlayerBar).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_position_is_told_twice_a_second_at_most_and_after_a_seek() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let reader = Asks {
        player: true,
        ..Asks::default()
    };
    fx.install(wasm, "reader", reader);
    fx.install(wasm, "blind", Asks::default());
    fx.start();
    fx.enable("reader").await;
    fx.enable("blind").await;
    let position = |ms| AudioEvent::Position(Duration::from_millis(ms));
    let told = |fx: &Fixture| fx.text("reader", PluginSlot::Settings);

    // The engine reports the position many times a second.
    for step in 1..=20 {
        fx.app.on_audio_event(position(60_000 + step * 10)).await;
    }
    // The first is passed on, and the rest come too soon after it.
    eventually("the first position", || {
        (told(&fx)? == "position:60010:1").then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(told(&fx).as_deref(), Some("position:60010:1"));

    // A jump back is a seek, and is passed on at once.
    fx.app.on_audio_event(position(5_000)).await;
    eventually("the position after a seek", || {
        (told(&fx)? == "position:5000:2").then_some(())
    })
    .await;
    // So is a jump ahead.
    fx.app.on_audio_event(position(30_000)).await;
    eventually("the position after a seek ahead", || {
        (told(&fx)? == "position:30000:3").then_some(())
    })
    .await;

    // Steady playing is passed on again half a second later, which is
    // when the core next says where it is.
    tokio::time::sleep(Duration::from_millis(500)).await;
    fx.app.on_audio_event(position(31_000)).await;
    eventually("the next position", || {
        (told(&fx)? == "position:31000:4").then_some(())
    })
    .await;

    assert!(fx.widgets("blind", PluginSlot::Settings).is_empty());
}

// One thread, so that nothing is heard while the events are sent.
#[tokio::test]
async fn what_was_missed_while_far_behind_is_made_up_for() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let reader = Asks {
        player: true,
        ..Asks::default()
    };
    fx.install(wasm, "reader", reader);
    fx.start();
    fx.enable("reader").await;

    // A change of the player and something the user did, and after them
    // more events than are kept for one who is behind.
    fx.send(Command::SetVolume(0.25)).await;
    fx.act("reader", "ping", "missed").await;
    for step in 0..300 {
        let position = AudioEvent::Position(Duration::from_millis(step));
        fx.app.on_audio_event(position).await;
    }

    eventually("how the player stands", || {
        fx.text("reader", PluginSlot::PlayerBar)
            .filter(|text| text.ends_with("|0.25"))
    })
    .await;
    eventually("the answer to what the user did", || {
        (fx.text("reader", PluginSlot::Overlay)? == "pong:missed").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_is_controlled_only_by_a_plugin_allowed_to() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let driver = Asks {
        control: true,
        ..Asks::default()
    };
    fx.install(wasm, "driver", driver);
    fx.install(wasm, "blind", Asks::default());
    fx.start();
    fx.enable("driver").await;
    fx.enable("blind").await;
    assert_eq!(
        fx.info("driver").expect("listed").permissions,
        ["player_control"]
    );
    fx.send(Command::SetVolume(0.8)).await;

    assert_eq!(fx.ask("blind", "volume", "0.3").await, "asked");
    assert_eq!(fx.ask("blind", "pause", "").await, "asked");
    assert_eq!(fx.app.snapshot().volume, 0.8);

    assert_eq!(fx.ask("driver", "volume", "0.3").await, "asked");
    assert_eq!(fx.app.snapshot().volume, 0.3);
    // Out of range is brought into it; not a number is dropped.
    fx.ask("driver", "volume", "7").await;
    assert_eq!(fx.app.snapshot().volume, 1.0);
    fx.ask("driver", "volume", "NaN").await;
    assert_eq!(fx.app.snapshot().volume, 1.0);
    // Control does not come with sight.
    assert_eq!(fx.ask("driver", "state", "").await, "stopped|-|1.00");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_services_lyrics_go_only_to_a_plugin_allowed_them_and_only_for_the_loaded_track() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let reader = Asks {
        lyrics: true,
        ..Asks::default()
    };
    fx.install(wasm, "singer", reader);
    fx.install(wasm, "blind", Asks::default());
    fx.start();
    fx.enable("singer").await;
    fx.enable("blind").await;
    assert_eq!(
        fx.info("singer").expect("listed").permissions,
        ["service_lyrics"]
    );
    let id = |n: usize| fx.tracks[n].id.to_string();

    // Nothing is loaded, so there is no track to have the lyrics of.
    assert_eq!(fx.ask("singer", "lyrics", &id(0)).await, "not-current");

    // The first track of the made-up catalogue has words without times.
    fx.send(Command::PlayTracks {
        tracks: fx.tracks.clone(),
        start: 0,
    })
    .await;
    assert_eq!(
        fx.ask("singer", "lyrics", &id(0)).await,
        "5 lines|Static on the kitchen radio|untimed|Source: Fake Music"
    );
    // Not for any other track, and not without the permission.
    assert_eq!(fx.ask("singer", "lyrics", &id(1)).await, "not-current");
    assert_eq!(fx.ask("singer", "lyrics", "nonsense").await, "not-current");
    assert_eq!(fx.ask("blind", "lyrics", &id(0)).await, "not-allowed");

    // The second has the time of each line, and the third has none.
    fx.send(Command::Next).await;
    assert_eq!(
        fx.ask("singer", "lyrics", &id(1)).await,
        "8 lines|Paper lanterns on the water|2000|Source: Fake Music"
    );
    fx.send(Command::Next).await;
    assert_eq!(fx.ask("singer", "lyrics", &id(2)).await, "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_to_a_host_not_listed_is_refused() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let asks = Asks {
        network: &["lrclib.net"],
        ..Asks::default()
    };
    fx.install(wasm, "fetcher", asks);
    fx.install(wasm, "offline", Asks::default());
    fx.start();
    fx.enable("fetcher").await;
    fx.enable("offline").await;
    assert_eq!(
        fx.info("fetcher").expect("listed").permissions,
        ["network:lrclib.net"]
    );

    // None of these leaves the machine: each is refused before anything
    // is sent.
    let refused = fx
        .ask("fetcher", "fetch", "https://example.com/lyrics")
        .await;
    assert_eq!(
        refused,
        "not-allowed:example.com is not listed under network in plugin.toml"
    );
    let refused = fx.ask("fetcher", "fetch", "http://lrclib.net/api").await;
    assert!(
        refused.starts_with("not-allowed:") && refused.contains("https"),
        "{refused}"
    );
    let refused = fx.ask("fetcher", "fetch", "https://sub.lrclib.net/").await;
    assert!(refused.starts_with("not-allowed:"), "{refused}");
    let refused = fx.ask("offline", "fetch", "https://lrclib.net/api").await;
    assert!(refused.starts_with("not-allowed:"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_sees_no_files_environment_or_arguments() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "snoop", Asks::default());
    fx.start();
    fx.enable("snoop").await;
    assert_eq!(fx.ask("snoop", "files", "").await, "false");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_never_returns_is_stopped_and_only_it() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "spinner", Asks::default());
    fx.install(wasm, "bystander", Asks::default());
    fx.start();
    fx.enable("spinner").await;
    fx.enable("bystander").await;

    fx.act("spinner", "loop", "").await;
    let stopped = fx
        .wait_info("spinner", "the loop to be stopped", |info| {
            info.error.is_some()
        })
        .await;
    assert!(!stopped.running && stopped.enabled);
    let why = stopped.error.unwrap_or_default();
    assert!(why.contains("ran for too long"), "{why}");
    assert!(fx.widgets("spinner", PluginSlot::Sidebar).is_empty());

    // Nothing else noticed.
    assert_eq!(fx.ask("bystander", "get", "anything").await, "<none>");
    assert!(fx.info("bystander").is_some_and(|info| info.running));

    // It is not started again behind the user's back...
    fx.send(Command::SetVolume(0.4)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(fx.info("spinner").is_some_and(|info| !info.running));
    // ...but switching it off and on tries once more.
    fx.disable("spinner").await;
    fx.wait_info("spinner", "the error to be cleared", |info| {
        info.error.is_none()
    })
    .await;
    fx.enable("spinner").await;
    assert_eq!(fx.ask("spinner", "get", "starts").await, "2");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_waits_for_ever_is_switched_off_and_only_it() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "sleeper", Asks::default());
    fx.install(wasm, "bystander", Asks::default());
    // Longer than a slow disk takes over what a plugin's `start` keeps.
    fx.start_impatient(Duration::from_secs(2));
    fx.enable("sleeper").await;
    fx.enable("bystander").await;
    assert_eq!(fx.ask("bystander", "get", "anything").await, "<none>");

    // Six seconds is for ever next to the limit, and short enough for
    // the thread to be gone soon after the test.
    fx.act("sleeper", "wait", "6").await;
    let stopped = fx
        .wait_info("sleeper", "the wait to be noticed", |info| {
            info.error.is_some()
        })
        .await;
    assert!(!stopped.running && stopped.enabled);
    let why = stopped.error.unwrap_or_default();
    assert!(why.contains("stopped answering"), "{why}");
    assert!(fx.widgets("sleeper", PluginSlot::Sidebar).is_empty());

    // Nothing else noticed, and the quick calls before, by now longer ago
    // than the limit, were not mistaken for a wait.
    assert!(fx.info("bystander").is_some_and(|info| info.running));
    assert_eq!(fx.ask("bystander", "get", "anything").await, "<none>");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_switched_off_in_the_middle_of_a_call_sees_and_sends_nothing_more() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let asks = Asks {
        player: true,
        lyrics: true,
        network: &["nobody.invalid"],
        ..Asks::default()
    };
    fx.install(wasm, "lingerer", asks);
    fx.start();
    fx.enable("lingerer").await;
    let asked = format!("https://nobody.invalid/ {}", fx.tracks[0].id);
    fx.begin("lingerer", "late", &asked).await;
    fx.disable("lingerer").await;

    // A song that begins after the user switched the plugin off.
    fx.send(Command::PlayTracks {
        tracks: vec![fx.tracks[0].clone()],
        start: 0,
    })
    .await;
    // Its `stop` keeps what it learned.
    let late = eventually("stop to be called", || {
        let kept: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&fx.stored("lingerer")).ok()?;
        kept.get("late").cloned()
    })
    .await;
    let told: Vec<&str> = late.split(" / ").collect();
    let refused = "failed:the plugin is being stopped";
    assert!(told[0].starts_with("stopped|-|"), "it saw the song: {late}");
    assert_eq!(told[1], refused, "it reached for the network");
    assert_eq!(told[2], refused, "it asked for the lyrics");
    assert!(!fx.stored("lingerer").contains("written-late"));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_plugin_keeps_is_not_undone_by_its_run_before() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "twice", Asks::default());
    fx.start();
    fx.enable("twice").await;
    fx.begin("twice", "wait", "2").await;
    fx.disable("twice").await;
    fx.enable("twice").await;
    fx.ask("twice", "set", "colour=blue").await;
    eventually("the first run to stop", || {
        fx.stored("twice").contains("stopped").then_some(())
    })
    .await;
    assert!(
        fx.stored("twice").contains("blue"),
        "{}",
        fx.stored("twice")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_or_too_much_memory_stops_the_plugin() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "crasher", Asks::default());
    fx.install(wasm, "hoarder", Asks::default());
    fx.start();
    fx.enable("crasher").await;
    fx.enable("hoarder").await;

    fx.act("crasher", "panic", "").await;
    let crashed = fx
        .wait_info("crasher", "the crash to be noticed", |info| {
            info.error.is_some()
        })
        .await;
    let why = crashed.error.unwrap_or_default();
    assert!(!crashed.running && why.contains("crashed"), "{why}");

    fx.act("hoarder", "hoard", "").await;
    let stopped = fx
        .wait_info("hoarder", "the hoard to be stopped", |info| {
            info.error.is_some()
        })
        .await;
    let why = stopped.error.unwrap_or_default();
    assert!(!stopped.running && why.contains("memory"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_plugin_renders_is_cut_down_to_size() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "flooder", Asks::default());
    fx.start();
    fx.enable("flooder").await;

    fx.act("flooder", "flood", "").await;
    let shown = eventually("the flood", || {
        Some(fx.widgets("flooder", PluginSlot::Overlay)).filter(|widgets| widgets.len() > 1)
    })
    .await;
    assert_eq!(shown.len(), 64);
    assert!(
        shown.iter().all(
            |widget| matches!(widget, PluginWidget::Text(text) if text.chars().count() == 2000)
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_asks_for_more_waits_to_be_agreed_to() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    let before = Asks {
        player: true,
        ..Asks::default()
    };
    fx.install(wasm, "grower", before);
    fx.start();
    fx.enable("grower").await;
    assert_eq!(fx.app.settings().plugins.granted["grower"], ["player"]);

    // An update of the plugin asks for the network as well.
    let after = Asks {
        network: &["lrclib.net"],
        ..before
    };
    fx.install(wasm, "grower", after);
    fx.host().rescan();
    let waiting = fx
        .wait_info("grower", "the plugin to wait for approval", |info| {
            info.needs_approval
        })
        .await;
    assert!(waiting.enabled && !waiting.running && waiting.error.is_none());
    assert_eq!(waiting.permissions, ["player", "network:lrclib.net"]);
    assert!(fx.widgets("grower", PluginSlot::Sidebar).is_empty());

    // Switching it on again is the user agreeing.
    fx.enable("grower").await;
    let running = fx.info("grower").expect("listed");
    assert!(running.running && !running.needs_approval);

    // An update that asks for less needs no one's agreement, and the
    // plugin is started afresh as what it now is.
    fx.install(wasm, "grower", Asks::default());
    fx.host().rescan();
    fx.wait_info("grower", "the smaller plugin to run", |info| {
        info.running && info.permissions.is_empty()
    })
    .await;
    assert_eq!(fx.ask("grower", "state", "").await, "stopped|-|1.00");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_enabled_without_agreement_is_not_run() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(
        wasm,
        "imported",
        Asks {
            player: true,
            ..Asks::default()
        },
    );
    fx.install(wasm, "harmless", Asks::default());
    // Enabled in the settings from the start, as after importing them,
    // with nothing agreed to.
    let mut settings = Settings::default();
    settings.plugins.enabled = vec!["imported".into(), "harmless".into(), "not-installed".into()];
    fx.app.restore(settings);
    fx.start();

    // One that asks for nothing has nothing to wait for.
    fx.wait_info("harmless", "the harmless plugin to run", |info| {
        info.running
    })
    .await;
    let waiting = fx.info("imported").expect("listed");
    assert!(waiting.enabled && waiting.needs_approval && !waiting.running);
    assert!(fx.info("not-installed").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_lets_plugins_stop_and_removal_stops_them() {
    let Some(wasm) = guest() else { return };
    let mut fx = Fixture::new();
    fx.install(wasm, "first", Asks::default());
    fx.install(wasm, "second", Asks::default());
    fx.start();
    fx.enable("first").await;
    fx.enable("second").await;
    // Both are through with their `start`, which writes to the disk, or the
    // two seconds they have at the end would be for that as well.
    fx.ask("first", "get", "starts").await;
    fx.ask("second", "get", "starts").await;

    // Uninstalled while running.
    std::fs::remove_dir_all(fx.dirs.user.join("second")).expect("removed");
    fx.host().rescan();
    eventually("the removed plugin to go", || {
        fx.info("second").is_none().then_some(())
    })
    .await;
    assert!(fx.widgets("second", PluginSlot::Sidebar).is_empty());

    let host = fx.host.take().expect("started");
    host.shutdown().await;
    assert!(fx.stored("first").contains("\"stopped\": \"yes\""));
    assert!(fx.stored("second").contains("\"stopped\": \"yes\""));
}

// The tests from here on run no plugin, so they need no WebAssembly target.

#[tokio::test(flavor = "multi_thread")]
async fn plugins_that_cannot_run_are_listed_with_the_reason() {
    let mut fx = Fixture::new();
    let put = |dir: &Path, id: &str, manifest: String, component: &[u8]| {
        let folder = dir.join(id);
        std::fs::create_dir_all(&folder).expect("made");
        std::fs::write(folder.join("plugin.toml"), manifest).expect("written");
        std::fs::write(folder.join("plugin.wasm"), component).expect("written");
    };
    let bundled = fx.dirs.bundled[0].clone();
    let user = fx.dirs.user.clone();
    put(
        &bundled,
        "shipped",
        manifest("shipped", Asks::default()),
        b"\0asm junk",
    );
    put(
        &user,
        "shipped",
        manifest("shipped", Asks::default()),
        b"\0asm other",
    );
    put(
        &user,
        "garbage",
        manifest("garbage", Asks::default()),
        b"not wasm at all",
    );
    put(
        &user,
        "service",
        manifest("service", Asks::default()).replace("background", "provider"),
        b"",
    );
    put(
        &user,
        "wrong-folder",
        manifest("right-name", Asks::default()),
        b"",
    );

    let mut settings = Settings::default();
    settings.plugins.enabled = vec!["garbage".into(), "service".into()];
    fx.app.restore(settings);
    fx.start();

    let garbage = fx
        .wait_info("garbage", "the bad component to be reported", |info| {
            info.error.is_some()
        })
        .await;
    assert!(garbage.enabled && !garbage.running && !garbage.needs_approval);
    let why = garbage.error.unwrap_or_default();
    assert!(why.contains("not a plugin this azmusic can run"), "{why}");

    let plugins = fx.app.plugins();
    let ids: Vec<_> = plugins
        .iter()
        .map(|plugin| (plugin.id.as_str(), plugin.first_party))
        .collect();
    // The bundled one comes first, and the user's copy of it is left out.
    assert_eq!(
        ids,
        [
            ("shipped", true),
            ("garbage", false),
            ("service", false),
            ("wrong-folder", false)
        ]
    );
    let why = |id: &str| fx.info(id).and_then(|info| info.error).unwrap_or_default();
    assert_eq!(why("shipped"), "");
    assert!(why("service").contains("not supported yet"));
    assert!(why("wrong-folder").contains("right-name"));
    assert!(fx.app.plugins().iter().all(|plugin| !plugin.running));

    fx.host.take().expect("started").shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_with_no_plugin_folders_tells_the_core_of_none() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.start();
    // It says so once, so the interface knows the list is in.
    let heard = tokio::time::timeout(Duration::from_secs(30), events.recv()).await;
    assert_eq!(
        heard.expect("in time").ok(),
        Some(azmusic_core::Event::PluginsChanged)
    );
    assert!(fx.app.plugins().is_empty());
    assert!(fx.scratch.path().exists());
    drop(fx.host.take());
}
