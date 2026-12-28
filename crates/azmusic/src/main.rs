// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic executable: reads the command line, sets up logging, and
//! starts the interface.

mod add_ons;
mod diagnostics;
mod local;
mod podcasts;
mod signals;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use azmusic_audio::{AudioEngine, MpvEngine, MpvOptions, NullEngine};
use azmusic_core::{App, Command, Event, SettingsFile};
use azmusic_integrations::autostart::{self, AutostartOptions};
use azmusic_integrations::discord;
use azmusic_integrations::mpris::{self, MprisOptions};
use azmusic_integrations::single_instance::{self, Activation, Claim, Launch};
use azmusic_integrations::tray::{self, TrayOptions};
use azmusic_integrations::updater;
use azmusic_plugin_host::{PluginDirs, PluginHost};
use azmusic_provider::testkit::FakeProvider;
use azmusic_provider::{Provider, SecretError, SecretStore};
use azmusic_provider_archive::ArchiveProvider;
use azmusic_provider_jellyfin::JellyfinProvider;
use azmusic_provider_local::LocalFiles;
use azmusic_provider_lyrion::LyrionProvider;
use azmusic_provider_podcasts::PodcastsProvider;
use azmusic_provider_radio::RadioProvider;
use azmusic_provider_subsonic::SubsonicProvider;
use azmusic_provider_upnp::UpnpProvider;
use azmusic_provider_ytmusic::{YtDlpResolver, YtMusicProvider};
use tokio::runtime::Handle;

const HELP: &str = "\
azmusic - a native desktop music client

Usage: azmusic [OPTIONS] [LINK]

Arguments:
  [LINK]  Open a link: azmusic://open?url=..., youtubemusic://open?url=...,
          or an https://music.youtube.com/... address

Options:
      --demo     Use a made-up catalogue and no sound, to try the interface
                 with no network
      --new-instance
                 Start even when azmusic is already running, instead of
                 bringing the running one to the front. The extra one does
                 not answer media keys and has no tray icon
  -h, --help     Print this help
  -V, --version  Print the version

Environment:
  AZMUSIC_LOG               Log filter, for example `debug` or
                            `azmusic_core=trace`
  AZMUSIC_AUDIO_OUTPUT      mpv audio output to use, for example `pipewire`,
                            `alsa`, or `null` for no sound
  AZMUSIC_DEMO_AUDIO        With --demo: an audio file or address that every
                            track plays
  AZMUSIC_DEMO_ADD_ON       With --demo, set to 1: the made-up service is as
                            an add-on source may be. There is something to
                            agree to before it is switched on, and it is
                            signed in to by an address to copy back
  AZMUSIC_DEMO_REQUIREMENTS With --demo, set to 1: look for yt-dlp and its
                            JavaScript runtime as without --demo, though
                            the made-up catalogue needs neither
  AZMUSIC_QUIT_AFTER_START  Close the window once it has shown. For testing
                            that the interface starts
  AZMUSIC_PLUGINS           More folders of plugins, separated by `:`, read
                            as the ones that ship with azmusic are
  AZMUSIC_SOURCES           More folders of add-on sources, separated by
                            `:`, looked in before the usual ones
  AZMUSIC_NO_UPDATE         Set to 1 to stop an AppImage looking for and
                            fetching newer versions of itself
  AZMUSIC_DISCORD_APP_ID    The id of a Discord application to show what
                            plays under, in place of azmusic's own

Settings are kept in $XDG_CONFIG_HOME/azmusic/settings.toml (usually
~/.config/azmusic/settings.toml). Plugins go in
$XDG_DATA_HOME/azmusic/plugins (usually ~/.local/share/azmusic/plugins).
Songs saved to play offline, and the offline playlists, are kept in
$XDG_DATA_HOME/azmusic/offline (usually ~/.local/share/azmusic/offline);
the ones saved under --demo in azmusic/demo-offline beside it.
";

/// How long the settings must stay unchanged before they are written, so a
/// dragged volume slider is one write.
const SETTINGS_QUIET: Duration = Duration::from_millis(500);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("azmusic {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let demo = args.iter().any(|a| a == "--demo");
    // A start-up check must test this build, not wake up a running one.
    let new_instance = args.iter().any(|a| a == "--new-instance")
        || std::env::var_os(azmusic_ui_qt::QUIT_AFTER_START_ENV).is_some();

    let log = diagnostics::init_logging();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        demo,
        "starting azmusic"
    );

    // Provider calls and stream resolving run here, off the Qt thread.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        // What blocks is a write to disk now and then: a handful of
        // threads at the most, where the default allows hundreds.
        .max_blocking_threads(8)
        .thread_name("azmusic-core")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("azmusic: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    // Before anything slow, so that two quick launches do not both start.
    let primary = if new_instance {
        None
    } else {
        let activation = Activation::from_args(&args);
        // What the launcher gave this launch, which is what lets the
        // running azmusic bring its window to the front.
        let launch = Launch::from_env();
        let claim = single_instance::claim(azmusic_ui_qt::APP_ID, &activation, &launch);
        match runtime.block_on(claim) {
            Ok(Claim::HandedOver) => {
                tracing::info!("azmusic is already running; handed over to it");
                return ExitCode::SUCCESS;
            }
            Ok(Claim::Primary(primary)) => Some(primary),
            Err(error) => {
                tracing::warn!(%error, "could not look for a running azmusic; starting anyway");
                None
            }
        }
    };

    // The audio engine must be created before the interface: see
    // `MpvEngine::new`.
    let Backends {
        providers,
        engine,
        local,
        add_ons,
        podcasts,
    } = if demo {
        demo_backends(runtime.handle())
    } else {
        backends(runtime.handle())
    };
    // The source the window shows where the settings name none that is
    // there: the first one.
    let provider_id = providers[0].id().clone();
    let app = match offline_dir(demo) {
        Some(folder) => App::with_offline(providers, engine, folder),
        None => {
            tracing::warn!("no home directory is set, so songs cannot be saved for offline");
            App::new(providers, engine)
        }
    };
    let settings_file = SettingsFile::in_user_config();
    match &settings_file {
        Some(file) => app.restore(file.load()),
        None => tracing::warn!("no home directory is set, so settings will not be kept"),
    }
    if demo
        && app.sources().first().is_some_and(|source| {
            !source.on && source.notice.as_ref().is_none_or(|notice| notice.agreed)
        })
    {
        // The settings are those of an ordinary run, and may switch on
        // only sources the demo does not have all of. Its made-up
        // service is what it is for, so that one is on whatever they say,
        // unless there is something of it to agree to first.
        let made_up = Command::SetSourceEnabled {
            provider: provider_id.clone(),
            on: true,
        };
        if let Err(error) = runtime.block_on(app.dispatch(made_up)) {
            tracing::warn!(%error, "the demo's made-up service could not be switched on");
        }
    }
    {
        let _inside_runtime = runtime.enter();
        app.spawn_engine_listener();
        if let Some(link) = azmusic_integrations::deep_link::from_args(&args) {
            single_instance::open_link(&app, link);
        }
    }
    // Finds out who is signed in, which is when a sign-in kept from an
    // earlier run is taken up. It needs the network, so the window does
    // not wait for it.
    runtime.spawn({
        let app = app.clone();
        async move { app.refresh_accounts().await }
    });
    // Looks for what playback needs that azmusic does not bring along.
    // It runs programs to ask their versions, so the window does not wait
    // for it either; the interface hears when the answer is there.
    runtime.spawn({
        let app = app.clone();
        async move { app.check_requirements().await }
    });
    // The folders of local music are the settings' to name and the
    // provider's to read: this joins the two.
    runtime.spawn(local::run(app.clone(), local));
    // New episodes of the podcasts that are followed are looked for
    // while that source is on show, and at no other time.
    if let Some(podcasts) = podcasts {
        runtime.spawn(podcasts::run(app.clone(), podcasts));
    }
    // An add-on source's program runs only while its source is on.
    runtime.spawn(add_ons::run(app.clone(), add_ons.clone()));
    if let Some(file) = settings_file.clone() {
        runtime.spawn(azmusic_core::keep_settings_saved(
            app.clone(),
            file,
            SETTINGS_QUIET,
        ));
    }

    // An extra instance stays off the bus: offering MPRIS would take the
    // media keys away from the one already running, and a second tray icon
    // would be one too many.
    if !new_instance {
        runtime.spawn(offer_mpris(app.clone()));
        runtime.spawn(offer_tray(app.clone()));
    }
    if let Some(primary) = primary {
        runtime.spawn(primary.run(app.clone()));
    }
    if keeps_login_entry(demo, new_instance) {
        runtime.spawn(autostart::run(
            app.clone(),
            AutostartOptions {
                app_id: azmusic_ui_qt::APP_ID.into(),
                name: "azmusic".into(),
                wm_class: "azmusic".into(),
            },
        ));
    }

    // What plays, on the user's Discord profile, when they switched that
    // on. An extra instance leaves Discord alone as it leaves the media
    // keys alone: two azmusics would each show a song. And `--demo`
    // promises no network, so its made-up songs go to nobody's profile
    // unless someone is trying the presence out under an application they
    // named for it.
    let presence = {
        let mut options = discord::Options::from_environment();
        if new_instance {
            options.left_alone = Some(
                "This azmusic was started beside another one, and leaves Discord to the first."
                    .to_owned(),
            );
        } else if demo && !discord::application_id_is_overridden() {
            options.left_alone =
                Some("The demo's made-up songs are not shown on Discord.".to_owned());
        }
        discord::spawn(runtime.handle(), app.clone(), options)
    };

    // Plugins: found, told to the core, and the ones switched on run.
    let plugin_dirs = plugin_dirs();
    let plugins_folder = plugin_dirs.as_ref().map(|dirs| dirs.user.clone());
    let mut places = diagnostics::places(settings_file.as_ref(), plugin_dirs.as_ref());
    // Where saved songs are kept, for the settings to say and the
    // diagnostics page to list: only while this run can save at all.
    if let Some(folder) = offline_dir(demo).filter(|_| app.offline_source().is_some()) {
        places.push((azmusic_ui_qt::offline::FOLDER_PLACE.to_owned(), folder));
    }
    let plugins = plugin_dirs.map(|dirs| {
        let _inside_runtime = runtime.enter();
        PluginHost::start(app.clone(), dirs)
    });

    // An AppImage keeps itself up to date; anything else is left to the
    // system. `--demo` promises no network, so it never looks.
    let updater = (!demo).then(|| updater::spawn(runtime.handle(), app.clone()));
    // Heard again after the window has closed, to tell a restart from a
    // quit without depending on which task woke first.
    let mut heard = app.subscribe();

    // Ctrl+C and `kill` close azmusic as Quit does, so that nothing it
    // started is left running. Ended at once after all, it first ends
    // the add-ons' programs, which nothing else would.
    signals::quit_when_told(runtime.handle(), app.clone(), {
        let add_ons = add_ons.clone();
        move || add_ons::end_now(&add_ons)
    });

    // Keeps the Qt registration code generated in the UI crate from being
    // dropped by the linker.
    cxx_qt::init_crate!(azmusic_ui_qt);

    let code = azmusic_ui_qt::run(azmusic_ui_qt::Context {
        app: app.clone(),
        runtime: runtime.handle().clone(),
        provider: provider_id,
        plugins_folder,
        log,
        places,
    });

    // What a source plays in a program of its own would play on.
    runtime.block_on(app.shut_down());
    runtime.block_on(add_ons::shut_down(&add_ons));

    // The song comes off the Discord profile, however the window closed.
    runtime.block_on(presence.shutdown());

    // Plugins are told they are stopping, and given a moment to answer.
    if let Some(plugins) = plugins {
        runtime.block_on(plugins.shutdown());
    }

    // A change made in the last moments may still be waiting to be written.
    if let Some(file) = &settings_file {
        let settings = app.settings();
        if file.load() != settings
            && let Err(error) = file.save(&settings)
        {
            tracing::warn!(%error, "could not save the settings");
        }
    }
    let restart = updater.is_some_and(|updater| {
        updater.supported() && (updater.restart_requested() || restart_was_asked(&mut heard))
    });
    // Do not wait for requests still in flight when the window has closed.
    runtime.shutdown_background();
    if restart {
        // Returns only if the new version could not be started.
        let error = updater::restart();
        tracing::error!(%error, "could not start the new version");
        return ExitCode::FAILURE;
    }
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Whether this run keeps the desktop's autostart entry in step with the
/// *Launch at login* setting.
///
/// Only the azmusic the user means to have at login does. `--demo` is
/// for trying the interface, most often a build from the source tree,
/// and would point the entry at that build; an extra instance, which the
/// start-up check is too, runs beside the real one and leaves the
/// desktop to it. In both the switch still changes the setting, which
/// the next ordinary start acts on.
fn keeps_login_entry(demo: bool, new_instance: bool) -> bool {
    !demo && !new_instance
}

/// Whether a restart was among what the core sent while the window was
/// open. Only the latest few hundred events are still there to read, and
/// a restart is the last thing anyone asks for.
fn restart_was_asked(events: &mut tokio::sync::broadcast::Receiver<Event>) -> bool {
    use tokio::sync::broadcast::error::TryRecvError;
    loop {
        match events.try_recv() {
            Ok(Event::RestartRequested) => return true,
            Ok(_) | Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => return false,
        }
    }
}

/// Where songs saved to play offline, and the offline playlists, are
/// kept: `azmusic/offline` under `XDG_DATA_HOME`, or `None` when the user
/// has no home directory to hold it.
///
/// `--demo` has a folder of its own beside it. What it saves is a made-up
/// service's made-up songs, which must not turn up among the real ones,
/// and an ordinary run may have the real folder open at the same moment.
fn offline_dir(demo: bool) -> Option<PathBuf> {
    data_dir(if demo { "demo-offline" } else { "offline" })
}

/// A folder of azmusic's own under `XDG_DATA_HOME`, for what is the
/// user's and is to be kept: `azmusic/<name>` there. `None` when the user
/// has no home directory to hold it. Nothing is made here.
fn data_dir(name: &str) -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
            Some(PathBuf::from(home).join(".local/share")).filter(|dir| dir.is_absolute())
        })?;
    Some(data.join("azmusic").join(name))
}

/// Where plugins are looked for and where they keep what they store, or
/// `None` when the user has no home directory to hold either.
///
/// The plugins that ship with azmusic are beside the program, in
/// `../lib/azmusic/plugins` from where it is, which is where a package
/// and the AppImage put them; `AZMUSIC_PLUGINS` names more such folders,
/// for a development build. The user's own are under `XDG_DATA_HOME`.
fn plugin_dirs() -> Option<PluginDirs> {
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let base = |variable: &str, fallback: &str| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.as_ref().map(|home| home.join(fallback)))
            .map(|dir| dir.join("azmusic").join("plugins"))
    };
    let user = base("XDG_DATA_HOME", ".local/share")?;
    let state = base("XDG_STATE_HOME", ".local/state")?;

    let mut bundled: Vec<PathBuf> = std::env::var_os("AZMUSIC_PLUGINS")
        .map(|folders| std::env::split_paths(&folders).collect())
        .unwrap_or_default();
    bundled.retain(|dir| dir.is_absolute());
    let beside = std::env::current_exe().ok().and_then(|exe| {
        let prefix = exe.canonicalize().ok()?.parent()?.parent()?.to_path_buf();
        Some(prefix.join("lib").join("azmusic").join("plugins"))
    });
    bundled.extend(beside);
    Some(PluginDirs {
        bundled,
        user,
        state,
    })
}

/// Media keys and the desktop's player controls, for as long as the
/// application runs. Without a session bus the application still works.
async fn offer_mpris(app: App) {
    let options = MprisOptions {
        identity: "azmusic".into(),
        desktop_entry: azmusic_ui_qt::APP_ID.into(),
    };
    if let Err(error) = mpris::run(app, options).await {
        tracing::warn!(%error, "media keys and desktop player controls are unavailable");
    }
}

/// The tray icon, for as long as the application runs. Without a session
/// bus, or on a desktop with no tray, the application still works; the
/// window then closes instead of hiding.
async fn offer_tray(app: App) {
    let options = TrayOptions {
        id: azmusic_ui_qt::APP_ID.into(),
        title: "azmusic".into(),
        icon: tray::icon_name(azmusic_ui_qt::APP_ID),
    };
    if let Err(error) = tray::run(app, options).await {
        tracing::warn!(%error, "there will be no tray icon");
    }
}

/// The real service and the real audio output.
fn backends(runtime: &Handle) -> Backends {
    let secrets: Arc<dyn SecretStore> = Arc::new(SignInStore::default());
    let resolver = Arc::new(YtDlpResolver::new());
    let mut provider = YtMusicProvider::new(resolver).with_secrets(secrets.clone());
    // Where the sign-in is put for yt-dlp, for a user who chose to fetch
    // audio as their account: a directory that is theirs alone and gone
    // at logout.
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        provider = provider.with_cookie_dir(std::path::Path::new(&runtime).join("azmusic"));
    }
    let local = local_files();
    let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(provider), local.clone()];
    match JellyfinProvider::new(secrets.clone()) {
        Ok(jellyfin) => providers.push(Arc::new(jellyfin)),
        Err(error) => tracing::warn!(%error, "the Jellyfin source could not be set up"),
    }
    // The same crate speaks to an Emby server, under an id of its own.
    match JellyfinProvider::emby(secrets.clone()) {
        Ok(emby) => providers.push(Arc::new(emby)),
        Err(error) => tracing::warn!(%error, "the Emby source could not be set up"),
    }
    // Its covers are fetched by the provider and kept as files, since a
    // cover's address on such a server has the sign-in in it.
    let covers = local::cache_of(azmusic_provider_subsonic::PROVIDER_ID);
    match SubsonicProvider::new(secrets.clone(), covers) {
        Ok(subsonic) => providers.push(Arc::new(subsonic)),
        Err(error) => tracing::warn!(%error, "the Subsonic source could not be set up"),
    }
    // Lyrion's covers are kept as files for the same reason: a server
    // with a password wants it for a cover too.
    let covers = local::cache_of(azmusic_provider_lyrion::PROVIDER_ID);
    match LyrionProvider::new(secrets.clone(), covers) {
        Ok(lyrion) => providers.push(Arc::new(lyrion)),
        Err(error) => tracing::warn!(%error, "the Lyrion source could not be set up"),
    }
    // A media server on the user's own network. Making it sends nothing:
    // the network is searched only when the user asks for it.
    let covers = local::cache_of(azmusic_provider_upnp::PROVIDER_ID);
    match UpnpProvider::new(secrets.clone(), covers) {
        Ok(upnp) => providers.push(Arc::new(upnp)),
        Err(error) => tracing::warn!(%error, "the UPnP/DLNA source could not be set up"),
    }
    // The sources nobody signs in to. The two that keep something (the
    // stations kept, the shows followed) get a folder each; without a
    // home directory to hold one they are left out. None asks anything,
    // or makes its folder, before its source is on and asked something.
    if let Some(folder) = data_dir("radio") {
        providers.push(Arc::new(RadioProvider::new(folder)));
    }
    let podcasts = data_dir("podcasts").map(|folder| Arc::new(PodcastsProvider::new(folder)));
    if let Some(podcasts) = &podcasts {
        providers.push(podcasts.clone());
    }
    match ArchiveProvider::new() {
        Ok(archive) => providers.push(Arc::new(archive)),
        Err(error) => tracing::warn!(%error, "the Internet Archive source could not be set up"),
    }
    // The sources installed apart from azmusic come last. Each is read
    // from a file here; none of their programs is started yet.
    let add_ons = add_ons::installed(&providers, &secrets);
    for add_on in &add_ons {
        providers.push(add_on.clone());
    }
    Backends {
        providers,
        engine: mpv_engine(runtime),
        local,
        add_ons,
        podcasts,
    }
}

/// Everything music comes from and is played with.
struct Backends {
    /// The music sources, in the order they are listed in. Which of them
    /// are switched on is the settings' to say; the first is the one that
    /// is on where the settings name none.
    providers: Vec<Arc<dyn Provider>>,
    engine: Arc<dyn AudioEngine>,
    /// The local files source again, for the task that tells it its
    /// folders.
    local: Arc<LocalFiles>,
    /// The add-on sources again, for the task that ends their programs.
    /// None in a demo, which is for trying azmusic with nothing
    /// installed.
    add_ons: Vec<Arc<azmusic_provider_remote::RemoteProvider>>,
    /// The podcasts source again, for the task that has it look for new
    /// episodes. None in a demo, and none without a home directory to
    /// keep the shows in.
    podcasts: Option<Arc<PodcastsProvider>>,
}

/// The source that plays the music in folders on this computer. It reads
/// nothing until it is given folders.
fn local_files() -> Arc<LocalFiles> {
    Arc::new(LocalFiles::new(local::cache_dir()))
}

/// Where the sign-in is kept: the desktop keyring, or a private file on a
/// desktop that has none.
///
/// Which of the two is found out the first time the store is used, not at
/// start-up: asking the keyring can take seconds, and the window should
/// not wait for it.
#[derive(Default)]
struct SignInStore(tokio::sync::OnceCell<Arc<dyn SecretStore>>);

impl SignInStore {
    async fn store(&self) -> &Arc<dyn SecretStore> {
        self.0
            .get_or_init(azmusic_integrations::secrets::default_store)
            .await
    }
}

#[async_trait::async_trait]
impl SecretStore for SignInStore {
    fn place(&self) -> String {
        match self.0.get() {
            Some(store) => store.place(),
            None => "the desktop keyring, or a private file where there is none".into(),
        }
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.store().await.load(key).await
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.store().await.save(key, secret).await
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        self.store().await.clear(key).await
    }
}

/// A made-up catalogue, for working on the interface with no network.
///
/// Silent by default. With `AZMUSIC_DEMO_AUDIO` set to an audio file or
/// address, every track plays that through the real audio engine.
///
/// The made-up catalogue needs no program of the system's. With
/// `AZMUSIC_DEMO_REQUIREMENTS=1` it says it needs what the real provider
/// does, so that the notice about a missing yt-dlp can be seen and tested
/// without the real provider; nothing is played through yt-dlp.
///
/// With `AZMUSIC_DEMO_ADD_ON=1` it is as an add-on source may be: it is
/// off until the user has agreed to its notice in the settings, and is
/// signed in to by a page to open and the address it ends at to copy
/// back, which is [`FakeProvider::SIGNED_IN_ADDRESS`].
///
/// The local files source is there too, since it needs no network: it
/// is off unless the settings switch it on, and then a second source is
/// there to try the switcher with.
fn demo_backends(runtime: &Handle) -> Backends {
    // It says something before it saves a song, as a real service may,
    // so that the question can be seen and answered without one.
    let mut provider = FakeProvider::new()
        .with_generated(10_000)
        .with_save_notice(
            "Fake Music is made up, and so is this notice: a real service says here what \
             saving its songs means for your account. Nothing leaves this computer.",
        )
        .with_account_streams(
            "Fake Music is made up and does nothing with this. A real service says here who \
             is given your sign-in for each song.",
        );
    if std::env::var_os("AZMUSIC_DEMO_REQUIREMENTS").is_some_and(|value| value == "1") {
        provider = provider.with_requirements_of(Arc::new(YtDlpResolver::new()));
    }
    if std::env::var_os("AZMUSIC_DEMO_ADD_ON").is_some_and(|value| value == "1") {
        provider = provider.with_pasted_link().with_notice(
            "Fake Music is made up, and so is the risk in this notice: a real add-on says here \
             what using it could mean for your account with its service.\n\n\
             It says it before it is switched on at all, and asks again if it ever has \
             something else to say.",
        );
    }
    let local = local_files();
    let (provider, engine): (Arc<dyn Provider>, Arc<dyn AudioEngine>) =
        match std::env::var("AZMUSIC_DEMO_AUDIO") {
            Ok(url) if !url.is_empty() => {
                (Arc::new(provider.with_stream_url(url)), mpv_engine(runtime))
            }
            _ => (Arc::new(provider), Arc::new(NullEngine::new())),
        };
    Backends {
        providers: vec![provider, local.clone()],
        engine,
        local,
        add_ons: Vec::new(),
        podcasts: None,
    }
}

/// The libmpv engine, or a silent one if mpv cannot start, so the rest of
/// the application stays usable and the reason is visible.
fn mpv_engine(runtime: &Handle) -> Arc<dyn AudioEngine> {
    let options = MpvOptions {
        audio_output: std::env::var("AZMUSIC_AUDIO_OUTPUT")
            .ok()
            .filter(|output| !output.is_empty()),
        runtime: Some(runtime.clone()),
    };
    match MpvEngine::new(&options) {
        Ok(engine) => Arc::new(engine),
        Err(error) => {
            tracing::error!(%error, "could not start the audio engine; there will be no sound");
            Arc::new(NullEngine::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_ordinary_run_keeps_the_login_entry() {
        assert!(keeps_login_entry(false, false));
        // `--demo`, `--new-instance` (and so the start-up check), and
        // the two together.
        assert!(!keeps_login_entry(true, false));
        assert!(!keeps_login_entry(false, true));
        assert!(!keeps_login_entry(true, true));
    }
}
