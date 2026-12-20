//! Glue between the Slint window and `slate-core`. Contains no business logic:
//! every method forwards to a core command on the tokio runtime and publishes
//! the result with `upgrade_in_event_loop`.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use slate_core::commands::{auth, playback, utility};
use slate_core::controller::{Controller, Outcome, PlayFailure};
use slate_core::queue::{Repeat, Track};
use slate_core::{AppHandle, AppState, EventSink, Events};
use slint::{ComponentHandle, Image, Weak};

use crate::bootstrap::{AppWindow, Screen};
use crate::control::{Control, ControlFn, PositionFn};
use crate::debounce::Debounce;
use crate::images;

/// How long the queue file waits for further changes (see [`Backend::save`]).
const QUEUE_SAVE_DEBOUNCE: Duration = Duration::from_secs(1);
static QUEUE_SAVE: Debounce = Debounce::new();

/// Playback facts the ticker needs without touching the UI thread.
/// Carries out an `mcp:*` event: its name and payload.
type McpHandler = Box<dyn Fn(&str, serde_json::Value) + Send + Sync>;

#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) playing: AtomicBool,
    /// Wakes the ticker, which sleeps while nothing plays.
    playing_changed: tokio::sync::Notify,
    has_track: AtomicBool,
    /// Audio pipeline holds the current track (false for a restored, not yet started one).
    pub(crate) loaded: AtomicBool,
    pub(crate) shuffle: AtomicBool,
    pub(crate) current_id: AtomicU64,
    /// Volume before muting, as `f32` bits; 0 when not muted.
    pre_mute: AtomicU32,
    /// Latest position in seconds, as `f32` bits.
    pub(crate) position: AtomicU32,
    /// Where a seek or a track start just put playback, until the player reports it.
    position_target: Mutex<Option<(f32, std::time::Instant)>>,
    controller: OnceLock<Arc<Controller>>,
    /// Set once the backend exists; invoked when a track ends by itself.
    on_finished: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Invoked when playback broke off.
    on_audio_error: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Where the playing track broke off, (track id, seconds): Play goes on from there.
    broke_off: Mutex<Option<(u64, f32)>>,
    /// The spot Play last went on from after a break. Ending there again means the stream
    /// really is that short.
    went_on_from: Mutex<Option<(u64, f32)>>,
    /// What the system is asked for: (stay awake, keep the screen on).
    keep_awake: tokio::sync::watch::Sender<(bool, bool)>,
    /// Full-screen player or lyrics on show, as of the last position tick.
    fullscreen: AtomicBool,
    on_theme_file: OnceLock<Box<dyn Fn(serde_json::Value) + Send + Sync>>,
    on_advanced: OnceLock<Box<dyn Fn(serde_json::Value) + Send + Sync>>,
    on_dj_branch: OnceLock<Box<dyn Fn(serde_json::Value) + Send + Sync>>,
    /// MCP playback tools (`mcp:*` events).
    on_mcp: OnceLock<McpHandler>,
    /// The playing track, for the MCP server.
    pub(crate) now: Mutex<Option<crate::remote::NowInfo>>,
    #[cfg(target_os = "linux")]
    tray: tokio::sync::Mutex<Option<crate::platform::tray::TrayHandle>>,
    /// Track length in seconds, stored as `f32` bits.
    pub(crate) duration: AtomicU32,
    /// Seconds of the "Resume at" offer on screen, 0 when there is none.
    pub(crate) resume_secs: AtomicU32,
    login_url: Mutex<String>,
    /// Settings → "Colours from album art".
    pub(crate) tint_enabled: AtomicBool,
    /// The cover of the playing track, as decoded for the player bar.
    pub(crate) cover_px: Mutex<Option<crate::imgcache::Pixels>>,
    /// Its main colour, before it is made readable on the current theme.
    pub(crate) cover_color: Mutex<Option<crate::cover_tint::Rgb>>,
    /// The update notice on screen: version, release page.
    pub(crate) update: Mutex<Option<(String, String)>>,
    /// Bumped on every volume change so only the last of a drag is persisted.
    pub(crate) volume_seq: AtomicU64,
    /// The music video open in the player, 0 when none.
    pub(crate) video_id: AtomicU64,
    /// Linux: the task holding the global-shortcuts portal session.
    #[cfg(target_os = "linux")]
    global_keys: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Shared {
    fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::Relaxed);
        if playing {
            self.playing_changed.notify_one();
        }
    }

    pub(crate) fn duration(&self) -> f32 {
        f32::from_bits(self.duration.load(Ordering::Relaxed))
    }

    /// A seek or a track start moved playback to `secs`.
    fn expect_position(&self, secs: f32) {
        let mut target = self
            .position_target
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *target = Some((secs, std::time::Instant::now()));
    }

    /// The position to show for one polled from the player; see [`settle`].
    fn settled_position(&self, polled: f32) -> f32 {
        let mut target = self
            .position_target
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let expected = target.map(|(secs, at)| (secs, at.elapsed().as_secs_f32()));
        let last = f32::from_bits(self.position.load(Ordering::Relaxed));
        let (shown, settled) = settle(polled, last, expected);
        if settled {
            *target = None;
        }
        shown
    }
}

/// How long a seek may take to show up in the polled position.
const SEEK_SETTLE_SECS: f32 = 3.0;

/// The position to show, and whether the expected one (`(seconds, age)`) is done with.
///
/// While the player prerolls after a seek or a track change it still reports the old
/// position, or 0 when it has none to give. Shown as they are, those made the seek bar jump
/// back and forth.
fn settle(polled: f32, last: f32, expected: Option<(f32, f32)>) -> (f32, bool) {
    if let Some((secs, age)) = expected {
        if age < SEEK_SETTLE_SECS && !(secs - 1.5..=secs + age + 1.5).contains(&polled) {
            return (secs, false);
        }
        return (polled, true);
    }
    if polled <= 0.0 {
        return (last, true);
    }
    (polled, true)
}

#[cfg(test)]
mod settle_tests {
    use super::settle;

    #[test]
    fn a_seek_holds_until_the_player_gets_there() {
        // Still at the old position, or nothing to report: the target stays.
        assert_eq!(settle(10.0, 120.0, Some((120.0, 0.2))), (120.0, false));
        assert_eq!(settle(0.0, 120.0, Some((120.0, 0.4))), (120.0, false));
        // There, and playing on.
        assert_eq!(settle(120.6, 120.0, Some((120.0, 0.7))), (120.6, true));
        // A seek that never happened does not hold the bar for ever.
        assert_eq!(settle(13.0, 120.0, Some((120.0, 3.5))), (13.0, true));
    }

    #[test]
    fn a_new_track_never_shows_the_end_of_the_last_one() {
        assert_eq!(settle(241.0, 0.0, Some((0.0, 0.3))), (0.0, false));
        assert_eq!(settle(0.5, 0.0, Some((0.0, 0.5))), (0.5, true));
    }

    #[test]
    fn a_missing_position_keeps_the_last_one() {
        assert_eq!(settle(0.0, 42.0, None), (42.0, true));
        assert_eq!(settle(43.0, 42.5, None), (43.0, true));
    }
}

/// Receives core events on arbitrary threads and republishes them to the UI.
struct UiSink {
    ui: Weak<AppWindow>,
    shared: Arc<Shared>,
}

impl EventSink for UiSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        match event {
            "dj-branch" => {
                if let Some(cb) = self.shared.on_dj_branch.get() {
                    cb(payload);
                }
            }
            "audio-error" => {
                let kind = payload
                    .get("kind")
                    .and_then(|k| k.as_str())
                    .unwrap_or("unknown");
                let detail = payload.get("message").and_then(|m| m.as_str());
                let msg = audio_error_text(kind, detail);
                self.shared.set_playing(false);
                if let Some(cb) = self.shared.on_audio_error.get() {
                    cb();
                }
                let _ = self.ui.upgrade_in_event_loop(move |w| {
                    w.set_error(msg.into());
                    w.set_playing(false);
                });
            }
            "track-advanced" => {
                if let Some(cb) = self.shared.on_advanced.get() {
                    cb(payload);
                }
            }
            "theme-file-changed" => {
                if let Some(cb) = self.shared.on_theme_file.get() {
                    cb(payload);
                }
            }
            "track-finished" => {
                // Queue advance decides whether playback continues.
                if let Some(cb) = self.shared.on_finished.get() {
                    cb();
                }
            }
            e if e.starts_with("mcp:") => {
                if let Some(cb) = self.shared.on_mcp.get() {
                    cb(e, payload);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
pub struct Backend {
    pub(crate) rt: tokio::runtime::Handle,
    pub(crate) app: AppHandle,
    pub(crate) ui: Weak<AppWindow>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) lib: Arc<crate::library::LibState>,
    pub(crate) images: Arc<crate::imgcache::ImageCache>,
    pub(crate) nav: Arc<Mutex<crate::pages::Nav>>,
    pub(crate) lyrics: Arc<Mutex<Vec<slate_core::lyrics::Line>>>,
    pub(crate) lyric_index: Arc<AtomicI32>,
    /// Timing offset of the playing track's synced lyrics (ms); 0 until lyrics are shown.
    pub(crate) lyric_offset_ms: Arc<AtomicI32>,
    /// A lyrics view (panel or full screen) is open: only then is the offset file read.
    pub(crate) lyrics_visible: Arc<AtomicBool>,
    pub(crate) pending_scrobble: Arc<Mutex<Option<(String, String)>>>,
    pub(crate) favs: Arc<Mutex<crate::favorites::Favs>>,
    pub(crate) theme: crate::themes::SharedTheme,
    pub(crate) video: crate::video::SharedVideo,
    pub(crate) theme_watcher: Arc<Mutex<Option<slate_core::theme_config::ThemeWatcher>>>,
    pub(crate) profile: Arc<crate::profile::LoadedProfile>,
    pub(crate) pkce: Arc<crate::pkce::PendingPkce>,
    pub(crate) pending_link: Arc<Mutex<Option<String>>>,
    pub(crate) in_main: Arc<AtomicBool>,
}

impl Backend {
    /// Creates the backend and starts core initialisation in the background.
    pub fn start(
        rt: tokio::runtime::Handle,
        window: &AppWindow,
        initial_theme: slate_core::theme::Theme,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        shared.tint_enabled.store(
            crate::uiprefs::UiPrefs::load().cover_colors,
            Ordering::Relaxed,
        );
        let sink = UiSink {
            ui: window.as_weak(),
            shared: Arc::clone(&shared),
        };
        let app = AppHandle::new(Events::new(Arc::new(sink)));
        let backend = Self {
            rt,
            app,
            ui: window.as_weak(),
            shared,
            lib: Arc::new(crate::library::LibState::default()),
            images: Arc::new(crate::imgcache::ImageCache::default()),
            nav: Arc::new(Mutex::new(crate::pages::Nav::default())),
            lyrics: Arc::new(Mutex::new(Vec::new())),
            lyric_index: Arc::new(AtomicI32::new(-1)),
            lyric_offset_ms: Arc::new(AtomicI32::new(0)),
            lyrics_visible: Arc::new(AtomicBool::new(false)),
            pending_scrobble: Arc::new(Mutex::new(None)),
            favs: Arc::new(Mutex::new(crate::favorites::Favs::default())),
            theme: Arc::new(Mutex::new(initial_theme)),
            video: Arc::new(Mutex::new(None)),
            profile: Arc::new(Mutex::new(None)),
            pkce: Arc::new(Mutex::new(None)),
            pending_link: Arc::new(Mutex::new(None)),
            in_main: Arc::new(AtomicBool::new(false)),
            theme_watcher: Arc::new(Mutex::new(None)),
        };
        backend.images.set_scale(window.window().scale_factor());
        let finished = backend.clone();
        let _ = backend
            .shared
            .on_finished
            .set(Box::new(move || finished.track_ended()));
        let broken = backend.clone();
        let _ = backend
            .shared
            .on_audio_error
            .set(Box::new(move || broken.playback_broke_off()));
        let advanced = backend.clone();
        let _ = backend
            .shared
            .on_advanced
            .set(Box::new(move |v| advanced.track_advanced(v)));
        let remote = backend.clone();
        let _ = backend
            .shared
            .on_mcp
            .set(Box::new(move |e, v| remote.mcp_event(e, v)));
        let dj = backend.clone();
        let _ = backend
            .shared
            .on_dj_branch
            .set(Box::new(move |v| dj.dj_branch(&v)));
        let themed = backend.clone();
        let _ = backend
            .shared
            .on_theme_file
            .set(Box::new(move |v| themed.theme_file_changed(v)));
        backend.init();
        backend.spawn_ticker();
        backend
    }

    pub(crate) fn ui<F: FnOnce(AppWindow) + Send + 'static>(&self, f: F) {
        let with_sync = move |w: AppWindow| {
            let handle = w.clone_strong();
            f(w);
            crate::mini::sync(&handle);
            crate::strip::sync(&handle);
        };
        if self.ui.upgrade_in_event_loop(with_sync).is_err() {
            tracing::debug!("UI already closed; dropping update");
        }
    }

    pub(crate) fn state(&self) -> Option<Arc<AppState>> {
        self.app.try_state()
    }

    fn init(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let t0 = std::time::Instant::now();
            let app = this.app.clone();
            // AppState::new does blocking disk and keyring work.
            let built = tokio::task::spawn_blocking(move || AppState::try_new(app)).await;
            let state = match built {
                Ok(Ok(s)) => Arc::new(s),
                Ok(Err(e)) => {
                    tracing::error!("core initialisation failed: {}", e.log_safe());
                    this.core_failed();
                    return;
                }
                Err(e) => {
                    tracing::error!("core initialisation failed: {e}");
                    this.core_failed();
                    return;
                }
            };
            if !this.app.install(Arc::clone(&state)) {
                tracing::error!("AppState installed twice");
                return;
            }
            this.install_platform(Arc::clone(&state));

            let (hide_explicit, hide_ai) =
                slate_core::commands::utility::get_content_filter(&state);
            let content_prefs =
                slate_core::controller::ContentPrefs::hiding(hide_explicit, hide_ai);
            crate::library::set_content_hide(content_prefs);
            let volume = state.load_settings().map(|s| s.volume).unwrap_or(1.0);
            this.ui(move |w| w.set_volume(volume));
            // Settings → General "Start at half volume": set once here, before anything plays;
            // later changes (slider, keys, MPRIS) are left alone for the session.
            let prefs = crate::uiprefs::UiPrefs::load();
            crate::device_memory::set_enabled(prefs.device_memory);
            #[cfg(target_os = "linux")]
            crate::platform::track_notify::set_enabled(prefs.track_notifications);
            // Off (the default) asks nothing and changes nothing.
            if prefs.reduce_motion != 0 {
                this.apply_motion(prefs.reduce_motion);
            }
            if prefs.start_half_volume {
                this.set_volume(START_VOLUME);
            }

            // Decide the screen first, from the saved settings alone: no
            // network, and nothing below has to finish before it shows.
            let saved = auth::restore_saved_tokens(&state).await;
            match &saved {
                Ok(Some(_)) => this.ui(|w| w.set_screen(Screen::Main)),
                Ok(None) => this.ui(|w| w.set_screen(Screen::Login)),
                Err(e) => {
                    tracing::warn!("saved session unusable: {}", e.log_safe());
                    let msg = format!("Session expired: {}", e.log_safe());
                    this.ui(move |w| {
                        w.set_login_status(msg.into());
                        w.set_screen(Screen::Login);
                    });
                }
            }
            tracing::debug!("[startup] screen chosen at {:?}", t0.elapsed());

            slate_core::startup::run_startup(&this.app).await;
            this.start_theme_watcher();

            let controller = Arc::new(Controller::new(Arc::clone(&state), this.app.clone()));
            controller.set_content_prefs(content_prefs);
            let (shuffle, repeat, autoplay) = controller.load_modes().await;
            controller.set_modes(shuffle, repeat, autoplay).await;
            match controller.restore().await {
                Ok(Some(track)) => this.show_track(&track, false),
                Ok(None) => {}
                Err(e) => tracing::warn!("queue restore failed: {}", e.log_safe()),
            }
            let _ = this.shared.controller.set(Arc::clone(&controller));
            // Lets the MCP tools evaluate a smart playlist (only called when an agent asks).
            let for_mcp = this.clone();
            let _ = state.smart_bridge.set(Arc::new(move |id: String| {
                let this = for_mcp.clone();
                Box::pin(async move {
                    this.evaluate_smart(&id)
                        .await
                        .map(|(list, tracks)| (list.name, tracks))
                })
            }));
            this.shared.shuffle.store(shuffle, Ordering::Relaxed);
            this.ui(move |w| {
                w.set_shuffle(shuffle);
                w.set_repeat(i32::from(repeat.as_u8()));
            });
            this.refresh_queue_info().await;
            tracing::debug!("[startup] queue restored at {:?}", t0.elapsed());

            if matches!(saved, Ok(Some(_))) {
                // The country and user id the first pages need.
                auth::refresh_saved_session(&state).await;
                tracing::debug!("[startup] session refreshed at {:?}", t0.elapsed());
                this.enter_main();
            }
        });
    }

    /// Polls the audio position twice a second while something is playing, and
    /// sleeps (no timer, no wakeups) while nothing is.
    fn spawn_ticker(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let mut wanted = this.shared.keep_awake.subscribe();
            while wanted.changed().await.is_ok() {
                let (awake, screen) = *wanted.borrow_and_update();
                if let Some(state) = this.state() {
                    utility::keep_awake(&state, awake, screen).await;
                }
            }
        });
        let this = self.clone();
        self.rt.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(500));
            loop {
                if !this.shared.playing.load(Ordering::Relaxed) {
                    this.keep_awake(false, false);
                    // A stored permit from an earlier start only costs one
                    // extra pass through this check.
                    this.shared.playing_changed.notified().await;
                    tick.reset();
                    continue;
                }
                tick.tick().await;
                if !this.shared.playing.load(Ordering::Relaxed) {
                    continue;
                }
                let Some(state) = this.state() else { continue };
                let Ok(polled) = playback::get_playback_position(&state).await else {
                    continue;
                };
                let pos = this.shared.settled_position(polled);
                this.keep_awake(true, this.shared.fullscreen.load(Ordering::Relaxed));
                this.shared.position.store(pos.to_bits(), Ordering::Relaxed);
                this.resume_dismiss_if_past(pos);
                // Crossfade: near the end of a track the next one may start as a fade.
                if let Some(ctl) = this.controller() {
                    if let Some(outcome) = ctl.maybe_crossfade(pos, this.shared.duration()).await {
                        this.apply(outcome).await;
                        continue;
                    }
                }
                this.publish_now();
                this.update_lyric_position(pos);
                let dur = this.shared.duration();
                let progress = if dur > 0.0 {
                    (pos / dur).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let text = images::format_time(pos);
                let shared = Arc::clone(&this.shared);
                this.ui(move |w| {
                    let full = w.get_fullscreen() || w.get_lyrics_full();
                    shared.fullscreen.store(full, Ordering::Relaxed);
                    w.set_progress(progress);
                    w.set_position_text(text.into());
                });
            }
        });
    }

    /// Asks the system not to suspend (and with `screen` not to blank) until told otherwise.
    pub(crate) fn keep_awake(&self, awake: bool, screen: bool) {
        self.shared.keep_awake.send_if_modified(|w| {
            let changed = *w != (awake, screen);
            *w = (awake, screen);
            changed
        });
    }

    // ---- login ----

    pub fn start_login(&self) {
        let this = self.clone();
        self.ui(|w| {
            w.set_login_busy(true);
            w.set_login_status("".into());
        });
        self.rt.spawn(async move {
            if let Err(msg) = this.run_login().await {
                this.ui(move |w| {
                    w.set_login_status(msg.into());
                    w.set_login_busy(false);
                    w.set_login_has_code(false);
                });
            }
        });
    }

    async fn run_login(&self) -> Result<(), String> {
        let state = self
            .state()
            .ok_or("The core is still starting, try again.")?;
        let (id, secret) = auth::get_default_credentials().map_err(|e| e.log_safe())?;
        if id.is_empty() {
            return Err(
                "This build has no embedded TIDAL credentials, so device-code sign-in \
                        is unavailable."
                    .into(),
            );
        }
        let resp = auth::start_device_auth(&state, id.clone(), secret.clone())
            .await
            .map_err(|e| e.log_safe())?;

        let url = resp
            .verification_uri_complete
            .clone()
            .unwrap_or_else(|| resp.verification_uri.clone());
        let url = if url.starts_with("http") {
            url
        } else {
            format!("https://{url}")
        };
        if let Ok(mut g) = self.shared.login_url.lock() {
            *g = url.clone();
        }
        let qr_buf = images::qr(&url);
        let code = resp.user_code.clone();
        let shown_url = resp.verification_uri.clone();
        self.ui(move |w| {
            if let Some(buf) = qr_buf {
                w.set_login_qr(Image::from_rgba8(buf));
            }
            w.set_login_code(code.into());
            w.set_login_url(shown_url.into());
            w.set_login_has_code(true);
            w.set_login_status("Waiting for you to approve…".into());
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(resp.expires_in);
        let every = Duration::from_secs(resp.interval.max(2));
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(every).await;
            match auth::poll_device_auth(
                &state,
                self.app.clone(),
                resp.device_code.clone(),
                id.clone(),
                secret.clone(),
            )
            .await
            {
                Ok(Some(_)) => {
                    self.ui(|w| {
                        w.set_login_busy(false);
                        w.set_login_has_code(false);
                        w.set_screen(Screen::Main);
                    });
                    self.enter_main();
                    return Ok(());
                }
                Ok(None) => {}
                Err(e) => return Err(e.log_safe()),
            }
        }
        Err("The code expired. Try again.".into())
    }

    pub fn open_login_url(&self) {
        let url = self
            .shared
            .login_url
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if url.is_empty() {
            return;
        }
        self.rt.spawn_blocking(move || {
            if let Err(e) = open::that(&url) {
                tracing::warn!("could not open browser: {e}");
            }
        });
    }

    pub fn logout(&self) {
        self.cancel_bulk();
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(state) = this.state() else { return };
            // A queue write still waiting (debounced) or under way must not land after
            // `auth::logout` deletes this account's queue file.
            QUEUE_SAVE.cancel();
            crate::resume::forget();
            crate::device_memory::forget();
            if let Some(ctl) = this.controller() {
                ctl.stop_saving().await;
            }
            if let Err(e) = auth::logout(&state).await {
                tracing::warn!("logout: {}", e.log_safe());
            }
            this.shared.set_playing(false);
            this.shared.has_track.store(false, Ordering::Relaxed);
            this.shared.loaded.store(false, Ordering::Relaxed);
            this.set_now(None);
            if let Some(ctl) = this.controller() {
                ctl.clear_queue().await;
                ctl.forget_undo();
            }
            this.ui(|w| {
                w.set_has_track(false);
                w.set_playing(false);
                w.set_track_title("".into());
                w.set_track_artist("".into());
                w.set_track_cover(Image::default());
                w.set_track_badge(0);
                w.set_track_atmos(false);
                w.set_progress(0.0);
                w.set_screen(Screen::Login);
            });
        });
    }

    // ---- playback ----

    pub(crate) fn controller(&self) -> Option<Arc<Controller>> {
        self.shared.controller.get().cloned()
    }

    /// Publishes a controller outcome: UI, OS media surfaces, persistence.
    pub(crate) async fn apply(&self, outcome: Outcome) {
        match outcome {
            Outcome::Playing(track) => {
                self.shared.loaded.store(true, Ordering::Relaxed);
                for slot in [&self.shared.broke_off, &self.shared.went_on_from] {
                    if let Ok(mut s) = slot.lock() {
                        *s = None;
                    }
                }
                self.show_track(&track, true);
                #[cfg(target_os = "linux")]
                self.track_notification(&track);
                let quality = self
                    .controller()
                    .and_then(|c| c.stream_info())
                    .map(|i| crate::quality::describe(&i))
                    .unwrap_or_default();
                self.set_now_quality(quality.clone());
                self.ui(move |w| w.set_quality_text(quality.into()));
            }
            Outcome::Restarted => {
                self.shared.position.store(0, Ordering::Relaxed);
                self.shared.expect_position(0.0);
                self.ui(|w| {
                    w.set_progress(0.0);
                    w.set_position_text("0:00".into());
                });
            }
            Outcome::WaitForAgent => {
                self.set_playing(false);
                if !self.dj_wait() {
                    // Raced with the subscriber leaving: carry on as without a DJ.
                    if let Some(ctl) = self.controller() {
                        ctl.allow_autoplay_once();
                    }
                    self.next();
                }
            }
            Outcome::Stopped | Outcome::GaveUp | Outcome::Nothing => {
                if matches!(outcome, Outcome::GaveUp) {
                    self.ui(|w| w.set_error("Several tracks in a row could not be played.".into()));
                }
                if !matches!(outcome, Outcome::Nothing) {
                    self.set_playing(false);
                }
            }
            Outcome::Failed(f) => {
                let msg = match f {
                    PlayFailure::Unplayable => "Track unavailable.".to_string(),
                    PlayFailure::Filtered => {
                        "Hidden by your content filter (Settings → Playback).".to_string()
                    }
                    PlayFailure::Blocked(r) => r,
                    PlayFailure::Network => "Network error. Check your connection.".to_string(),
                    PlayFailure::RateLimited => {
                        "TIDAL is rate-limiting requests; try again shortly.".to_string()
                    }
                    PlayFailure::Transient(m) => format!("Playback failed: {m}"),
                };
                self.set_playing(false);
                self.ui(move |w| w.set_error(msg.into()));
            }
        }
        self.refresh_queue_info().await;
        self.save().await;
    }

    /// Settings → General "Notify on track change": only when the main window is not in
    /// front (someone looking at Slate already sees the new track).
    #[cfg(target_os = "linux")]
    fn track_notification(&self, track: &Track) {
        use crate::platform::track_notify;
        use slint::winit_030::WinitWindowAccessor;
        if !track_notify::enabled() {
            return;
        }
        let title = track.title().to_string();
        let artist = track.artist_name().to_string();
        let album = track.album_title().to_string();
        let cover_url = track.cover_id().map(|c| images::tidal_image_url(c, 160));
        let this = self.clone();
        self.ui(move |w| {
            let in_front = w.window().is_visible()
                && w.window()
                    .with_winit_window(|ww| ww.has_focus())
                    .unwrap_or(false);
            if in_front {
                return;
            }
            let inner = this.clone();
            this.rt.spawn(async move {
                // Usually cached already: the player bar loaded the same cover.
                let cover = match (inner.state(), cover_url) {
                    (Some(state), Some(url)) => inner.images.get_fit(&state, &url, 128).await,
                    _ => None,
                }
                .map(|p| {
                    let px = p.to_rgba();
                    track_notify::Cover {
                        width: px.width(),
                        height: px.height(),
                        rgba: px.as_bytes().to_vec(),
                    }
                });
                track_notify::show(&title, &artist, &album, cover).await;
            });
        });
    }

    pub(crate) fn shared_set_playing(&self, playing: bool) {
        self.set_playing(playing);
    }

    fn set_playing(&self, playing: bool) {
        self.shared.set_playing(playing);
        self.publish_now();
        self.ui(move |w| w.set_playing(playing));
        if let Some(state) = self.state() {
            let pos = f32::from_bits(self.shared.position.load(Ordering::Relaxed));
            let _ = playback::update_mpris_playback_status(&state, playing, Some(f64::from(pos)));
        }
    }

    /// Fills the player bar and OS metadata for `track`.
    fn show_track(&self, track: &Track, playing: bool) {
        let id = track.id.to_string();
        let last_position = f32::from_bits(self.shared.position.load(Ordering::Relaxed)).max(0.0);
        let left = self.shared.has_track.load(Ordering::Relaxed).then(|| {
            (
                self.shared.current_id.load(Ordering::Relaxed),
                self.shared.duration(),
                last_position,
            )
        });
        if let Some(state) = self.state() {
            // One atomic check when the MCP server is off.
            slate_core::mcp::hooks::track_changed(
                &state,
                track.id,
                track.title(),
                track.artist_name(),
                track.duration_secs() as u32,
                last_position as u32,
            );
        }
        self.shared.current_id.store(track.id, Ordering::Relaxed);
        self.resume_track_changed(left, (track.id, track.duration_secs()));
        self.device_check();
        self.refresh_favorite_ui();
        self.load_lyrics(track.id);
        let title = track.title().to_string();
        let artist = track.artist_name().to_string();
        let duration = track.duration_secs();
        let cover = track.cover_id().map(str::to_string);
        self.shared
            .duration
            .store(duration.to_bits(), Ordering::Relaxed);
        self.shared.position.store(0, Ordering::Relaxed);
        self.shared.has_track.store(true, Ordering::Relaxed);
        self.shared.set_playing(playing);
        self.set_now(Some(crate::remote::NowInfo::of(track)));

        if let Some(state) = self.state() {
            let album = track.album_title().to_string();
            let badges = crate::quality::track_badges(track);
            let year = Self::year_of(track);
            let mut meta = playback::MprisMetadata {
                track_id: track.id,
                title: title.clone(),
                artist: artist.clone(),
                album,
                art_url: cover
                    .as_deref()
                    .map(|c| images::tidal_image_url(c, 640))
                    .unwrap_or_default(),
                duration_secs: f64::from(duration),
                url: format!("https://tidal.com/track/{}", track.id),
                quality_text: crate::discord_ctx::quality_text(badges.tier, badges.atmos),
                playlist: String::new(),
                year,
                discord_hidden: false,
                album_artist: None,
                track_number: None,
                disc_number: None,
                content_created: None,
                user_rating: None,
            };
            // The playlist (and whether it stays off Discord) is looked up first so the
            // presence is published once, with the right text.
            let ticket = crate::discord_ctx::next_ticket();
            let this = self.clone();
            self.rt.spawn(async move {
                let (playlist, hidden) = this.discord_context().await;
                if !crate::discord_ctx::is_latest(ticket) {
                    return;
                }
                meta.playlist = playlist;
                meta.discord_hidden = hidden;
                let _ = playback::update_mpris_metadata(&state, meta);
                let _ = playback::update_mpris_playback_status(&state, playing, Some(0.0));
            });
        }
        #[cfg(target_os = "linux")]
        {
            let shared = Arc::clone(&self.shared);
            let tip = if artist.is_empty() {
                title.clone()
            } else {
                format!("{title} — {artist}")
            };
            self.rt.spawn(async move {
                if let Some(t) = shared.tray.lock().await.as_ref() {
                    t.set_tooltip(tip).await;
                }
            });
        }
        #[cfg(windows)]
        {
            let tip = if artist.is_empty() {
                title.clone()
            } else {
                format!("{title} — {artist}")
            };
            self.ui(move |_| crate::platform::win_tray::set_tooltip(&tip));
        }

        let dur_text = images::format_time(duration);
        let badges = crate::quality::track_badges(track);
        self.ui(move |w| {
            w.set_playing_id(id.into());
            w.set_quality_text("".into());
            w.set_track_badge(badges.tier);
            w.set_track_atmos(badges.atmos);
            w.set_track_title(title.into());
            w.set_track_artist(artist.into());
            w.set_duration_text(dur_text.into());
            w.set_position_text("0:00".into());
            w.set_progress(0.0);
            w.set_has_track(true);
            w.set_playing(playing);
        });
        if cover.is_none() {
            self.ui(|w| w.set_track_cover(Image::default()));
            self.clear_tint(track.id);
        }
        let track_id = track.id;
        if let (Some(uuid), Some(state)) = (cover, self.state()) {
            let this = self.clone();
            self.rt.spawn(async move {
                this.load_cover(state, track_id, images::tidal_image_url(&uuid, 320))
                    .await;
            });
        }
    }

    async fn load_cover(&self, state: Arc<AppState>, track_id: u64, url: String) {
        let mut fetch = std::pin::pin!(self.images.get(&state, &url));
        // The previous cover stays until this one is here, so a track change does not flash
        // an empty square; only a slow download clears it.
        let px = match tokio::time::timeout(Duration::from_millis(600), &mut fetch).await {
            Ok(px) => px,
            Err(_) => {
                if self.current_track_id() == Some(track_id) {
                    self.ui(|w| w.set_track_cover(Image::default()));
                }
                fetch.await
            }
        };
        if self.current_track_id() != Some(track_id) {
            return;
        }
        match px {
            Some(px) => {
                self.cover_arrived(track_id, px.clone());
                self.ui(move |w| w.set_track_cover(px.into_image()));
            }
            None => {
                self.ui(|w| w.set_track_cover(Image::default()));
                self.clear_tint(track_id);
            }
        }
    }

    pub(crate) async fn refresh_queue_info(&self) {
        self.publish_queue().await;
        if let Some(ctl) = self.controller() {
            ctl.refresh_gapless().await;
            // The checkmark follows the track it was set on (a track change drops it).
            let on = ctl.stop_after_pending().await;
            self.ui(move |w| w.set_stop_after_current(on));
        }
    }

    /// Queue + modes to disk once the changes have been quiet for [`QUEUE_SAVE_DEBOUNCE`]
    /// (a track change, a shuffle and a few queue edits in a row are one write); a quit
    /// writes what is still waiting ([`Backend::save_now`]).
    pub(crate) async fn save(&self) {
        let this = self.clone();
        QUEUE_SAVE.run_later(&self.rt, QUEUE_SAVE_DEBOUNCE, async move {
            this.save_now().await;
        });
    }

    /// Queue + modes to disk now (off the UI thread: the write is a blocking job).
    pub(crate) async fn save_now(&self) {
        let Some(ctl) = self.controller() else { return };
        if let Err(e) = ctl.save().await {
            tracing::warn!("could not save queue: {}", e.log_safe());
        }
        if let Err(e) = ctl.save_modes().await {
            tracing::warn!("could not save playback modes: {}", e.log_safe());
        }
    }

    pub fn next(&self) {
        self.advance(true);
    }

    /// The player reached the end of the stream.
    fn track_ended(&self) {
        let id = self.shared.current_id.load(Ordering::Relaxed);
        let pos = f32::from_bits(self.shared.position.load(Ordering::Relaxed));
        // In normal mode the engine watches for this itself and sends `audio-error`.
        let unwatched = self.state().is_some_and(|s| {
            s.exclusive_mode.load(Ordering::Relaxed) || s.bit_perfect.load(Ordering::Relaxed)
        });
        let preview = self
            .controller()
            .and_then(|c| c.stream_info())
            .is_some_and(|i| i.asset_presentation.as_deref() == Some("PREVIEW"));
        let again = self
            .shared
            .went_on_from
            .lock()
            .is_ok_and(|w| w.is_some_and(|(track, from)| track == id && pos - from < 5.0));
        if unwatched && !preview && !again && broke_off_early(pos, self.shared.duration()) {
            self.shared.set_playing(false);
            self.playback_broke_off();
            let msg = audio_error_text("interrupted", None);
            self.ui(move |w| {
                w.set_error(msg.into());
                w.set_playing(false);
            });
            return;
        }
        self.advance(false);
    }

    /// Playback failed or the stream broke off. The pipeline goes, and with it the audio
    /// device; Play starts the same track again from where it was.
    fn playback_broke_off(&self) {
        let id = self.shared.current_id.load(Ordering::Relaxed);
        let pos = f32::from_bits(self.shared.position.load(Ordering::Relaxed));
        if let Ok(mut b) = self.shared.broke_off.lock() {
            *b = (pos > 1.0).then_some((id, pos));
        }
        self.shared.loaded.store(false, Ordering::Relaxed);
        let this = self.clone();
        self.rt.spawn(async move {
            // Another track may have been started in the meantime.
            if this.shared.loaded.load(Ordering::Relaxed) {
                return;
            }
            if let Some(state) = this.state() {
                let _ = playback::stop_track(&state).await;
            }
        });
    }

    fn advance(&self, explicit: bool) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            // "Stop after this track": the track ended on its own and was the last one.
            // Not loaded any more, so Play starts it again instead of resuming.
            if !explicit && ctl.finish_if_stop_after().await {
                this.shared.loaded.store(false, Ordering::Relaxed);
                this.ui(|w| {
                    w.set_progress(0.0);
                    w.set_position_text("0:00".into());
                });
                this.apply(Outcome::Stopped).await;
                this.notify("Stopped after this track");
                return;
            }
            let outcome = ctl.next(explicit).await;
            this.apply(outcome).await;
        });
    }

    /// DJ: force a new genre block right now (manual trigger).
    pub fn dj_next(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            let outcome = ctl.dj_next().await;
            let failed = matches!(outcome, Outcome::Nothing);
            this.apply(outcome).await;
            if failed {
                // Say *why* the DJ did not come up instead of staying silent.
                let why = ctl.dj_status().unwrap_or_else(|| {
                    "The DJ could not pick a block. Check its endpoint in Settings → Playback."
                        .to_string()
                });
                this.ui(move |w| w.set_error(why.into()));
            }
        });
    }

    /// Set the listener's next DJ direction (consumed on the next genre pick).
    pub fn dj_direction(&self, text: String) {
        if let Some(ctl) = self.controller() {
            ctl.dj_set_direction(text);
        }
    }

    pub fn previous(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            let outcome = ctl.previous().await;
            this.apply(outcome).await;
        });
    }

    pub fn toggle_play(&self) {
        if !self.shared.has_track.load(Ordering::Relaxed) {
            return;
        }
        let this = self.clone();
        self.rt.spawn(async move {
            let (Some(state), Some(ctl)) = (this.state(), this.controller()) else {
                return;
            };
            // A restored track has no pipeline yet: start it instead of resuming.
            if !this.shared.loaded.load(Ordering::Relaxed) {
                let id = this.shared.current_id.load(Ordering::Relaxed);
                let from = this.shared.broke_off.lock().ok().and_then(|mut b| b.take());
                let from = from.filter(|(track, _)| *track == id).map(|(_, secs)| secs);
                let outcome = ctl.resume_current_at(from).await;
                let started = matches!(outcome, Outcome::Playing(_));
                this.apply(outcome).await;
                if let Some(secs) = from.filter(|_| started) {
                    this.shared
                        .position
                        .store(secs.to_bits(), Ordering::Relaxed);
                    this.shared.expect_position(secs);
                    if let Ok(mut w) = this.shared.went_on_from.lock() {
                        *w = Some((id, secs));
                    }
                } else if from.is_some() {
                    // Still no connection: the next try goes on from there as well.
                    if let Ok(mut b) = this.shared.broke_off.lock() {
                        *b = from.map(|secs| (id, secs));
                    }
                }
                return;
            }
            let was_playing = this.shared.playing.load(Ordering::Relaxed);
            let result = if was_playing {
                playback::pause_track(&state).await
            } else {
                playback::resume_track(&state).await
            };
            match result {
                Ok(()) => this.set_playing(!was_playing),
                Err(e) => {
                    let msg = e.log_safe();
                    this.ui(move |w| w.set_error(msg.into()));
                }
            }
        });
    }

    pub fn toggle_shuffle(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            let on = ctl.toggle_shuffle().await;
            this.shared.shuffle.store(on, Ordering::Relaxed);
            this.ui(move |w| w.set_shuffle(on));
            if let Some(state) = this.state() {
                let _ = playback::update_mpris_shuffle(&state, on);
            }
            this.refresh_queue_info().await;
            this.save().await;
        });
    }

    pub fn cycle_repeat(&self) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            let mode = ctl.cycle_repeat().await;
            this.publish_repeat(mode);
            ctl.refresh_gapless().await;
            this.save().await;
        });
    }

    fn publish_repeat(&self, mode: Repeat) {
        self.ui(move |w| w.set_repeat(i32::from(mode.as_u8())));
        if let Some(state) = self.state() {
            let _ = playback::update_mpris_loop_status(&state, mode.as_u8());
        }
    }

    pub fn seek(&self, fraction: f32) {
        let dur = self.shared.duration();
        if dur > 0.0 {
            self.seek_to_secs(fraction.clamp(0.0, 1.0) * dur);
        }
    }

    pub(crate) fn seek_to_secs(&self, secs: f32) {
        let secs = secs.max(0.0);
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(state) = this.state() else { return };
            if !this.shared.loaded.load(Ordering::Relaxed) {
                // Nothing to seek in yet: the bar goes back to the start.
                this.ui(|w| w.set_progress(0.0));
                return;
            }
            this.shared.expect_position(secs);
            if let Err(e) = playback::seek_track(&state, secs).await {
                tracing::warn!("seek: {}", e.log_safe());
                return;
            }
            slate_core::mcp::hooks::seeked(&state, secs as u32);
            this.resume_dismiss_if_past(secs);
            this.shared
                .position
                .store(secs.to_bits(), Ordering::Relaxed);
            this.publish_now();
            let dur = this.shared.duration();
            let text = images::format_time(secs);
            this.ui(move |w| {
                w.set_progress(if dur > 0.0 {
                    (secs / dur).clamp(0.0, 1.0)
                } else {
                    0.0
                });
                w.set_position_text(text.into());
            });
        });
    }

    /// Moves the volume by `notches` of 5 %, from the level the window shows.
    pub fn step_volume(&self, notches: i32) {
        let this = self.clone();
        self.ui(move |w| {
            let level = volume_after_steps(w.get_volume(), notches);
            this.set_volume(level);
        });
    }

    pub fn set_volume(&self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        self.ui(move |w| w.set_volume(level));
        let Some(state) = self.state() else { return };
        // Dragging the bar fires this per pointer event. The audible change is
        // immediate; persisting settings (decrypt, encrypt, write) waits until
        // the drag settles, and a stale value can no longer land after a newer one.
        let _ = state.audio_player.set_volume(level);
        self.device_note_volume(level);
        let seq = self.shared.volume_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if this.shared.volume_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = playback::set_volume(&state, level) {
                    tracing::warn!("set_volume: {}", e.log_safe());
                }
            })
            .await;
        });
    }

    pub(crate) fn current_track_id(&self) -> Option<u64> {
        let id = self.shared.current_id.load(Ordering::Relaxed);
        (id != 0).then_some(id)
    }

    pub fn seek_relative(&self, delta: f32) {
        let pos = f32::from_bits(self.shared.position.load(Ordering::Relaxed));
        self.seek_to_secs((pos + delta).clamp(0.0, self.shared.duration()));
    }

    pub fn toggle_mute(&self) {
        let pre = f32::from_bits(self.shared.pre_mute.load(Ordering::Relaxed));
        if pre > 0.0 {
            self.shared.pre_mute.store(0, Ordering::Relaxed);
            self.set_volume(pre);
        } else {
            let cur = self
                .state()
                .and_then(|s| s.load_settings())
                .map_or(1.0, |s| s.volume);
            if cur > 0.0 {
                self.shared.pre_mute.store(cur.to_bits(), Ordering::Relaxed);
                self.set_volume(0.0);
            }
        }
    }

    /// Entering the main screen: sidebar, then the landing page.
    pub fn enter_main(&self) {
        self.load_favorites();
        self.load_library();
        self.check_for_update();
        self.in_main.store(true, Ordering::Relaxed);
        if let Some(ctl) = self.controller() {
            ctl.resume_saving();
        }
        crate::resume::allow();
        crate::device_memory::allow();
        let pending = self.pending_link.lock().ok().and_then(|mut p| p.take());
        match pending {
            Some(link) => self.open_link(&link),
            None => self.navigate(crate::pages::Route::Home),
        }
    }

    /// The engine moved to the pre-armed track on its own.
    pub fn track_advanced(&self, payload: serde_json::Value) {
        let this = self.clone();
        self.rt.spawn(async move {
            let Some(ctl) = this.controller() else { return };
            if let Some(track) = ctl.on_track_advanced(&payload).await {
                this.apply(Outcome::Playing(track)).await;
            }
        });
    }

    /// A link given on the command line; opened once signed in.
    pub fn queue_link(&self, link: String) {
        if let Ok(mut p) = self.pending_link.lock() {
            *p = Some(link);
        }
    }

    /// A message from a later launch: "raise", or a link to open.
    pub fn handle_message(&self, msg: &str) {
        tracing::debug!(
            raise_only = msg == crate::ipc::RAISE,
            "message from another launch"
        );
        self.handle_control(Control::Raise);
        if msg == crate::ipc::RAISE {
            return;
        }
        if self.in_main.load(Ordering::Relaxed) {
            self.open_link(msg);
        } else {
            self.queue_link(msg.to_string());
        }
    }

    pub(crate) fn open_link(&self, link: &str) {
        use crate::deeplink::DeepLink;
        use crate::pages::Route;
        match crate::deeplink::parse(link) {
            Some(DeepLink::Album(id)) => self.navigate(Route::Album(id)),
            Some(DeepLink::Artist(id)) => self.navigate(Route::Artist(id)),
            Some(DeepLink::Playlist(u)) => self.navigate(Route::Playlist(u)),
            Some(DeepLink::Mix(m)) => self.navigate(Route::Mix(m)),
            Some(DeepLink::Track(id)) => self.play_track_id(&id.to_string()),
            Some(DeepLink::Video(id)) => self.play_video(id),
            None => tracing::debug!("ignored an unrecognised link"),
        }
    }

    // ---- external control (media keys, MPRIS, tray) ----

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn control_fn(&self) -> ControlFn {
        let this = self.clone();
        Arc::new(move |c| this.handle_control(c))
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn position_fn(&self) -> PositionFn {
        let shared = Arc::clone(&self.shared);
        Arc::new(move || {
            shared
                .has_track
                .load(Ordering::Relaxed)
                .then(|| f32::from_bits(shared.position.load(Ordering::Relaxed)))
        })
    }

    pub(crate) fn handle_control(&self, c: Control) {
        let playing = self.shared.playing.load(Ordering::Relaxed);
        let pos = f32::from_bits(self.shared.position.load(Ordering::Relaxed));
        match c {
            Control::Play if !playing => self.toggle_play(),
            Control::Pause if playing => self.toggle_play(),
            Control::PlayPause => self.toggle_play(),
            Control::Play | Control::Pause => {}
            Control::Stop => {
                self.resume_leave_current();
                let this = self.clone();
                self.rt.spawn(async move {
                    if let Some(state) = this.state() {
                        let _ = playback::stop_track(&state).await;
                    }
                    this.shared.loaded.store(false, Ordering::Relaxed);
                    this.set_playing(false);
                });
            }
            Control::Next => self.next(),
            Control::Previous => self.previous(),
            Control::SeekRelative(off) => self.seek_to_secs(pos + off as f32),
            Control::SetPosition(secs) => self.seek_to_secs(secs as f32),
            Control::SetVolume(v) => self.set_volume(v as f32),
            Control::VolumeStep(n) => self.step_volume(n),
            Control::Like => self.toggle_current_favorite(),
            Control::SetShuffle(want) => {
                if self.ui_shuffle() != want {
                    self.toggle_shuffle();
                }
            }
            Control::SetLoop(mode) => {
                let this = self.clone();
                self.rt.spawn(async move {
                    let Some(ctl) = this.controller() else { return };
                    let target = Repeat::from_u8(mode);
                    while ctl.cycle_repeat().await != target {}
                    this.publish_repeat(target);
                    this.save().await;
                });
            }
            Control::Raise => self.ui(|w| {
                let _ = w.show();
                crate::window_state::after_first_show(
                    w.window(),
                    slate_core::window_state::Which::Main,
                );
            }),
            Control::Quit => {
                let _ = slint::quit_event_loop();
            }
        }
    }

    fn ui_shuffle(&self) -> bool {
        self.shared.shuffle.load(Ordering::Relaxed)
    }

    /// The core could not start: say so on the login screen. The window is shown even
    /// when "Start minimized to tray" is on, since the tray is only set up once the core
    /// runs and the message would otherwise reach no one.
    fn core_failed(&self) {
        self.ui(|w| {
            w.set_login_status("Could not start the Slate core. See the log.".into());
            w.set_screen(Screen::Login);
            let _ = w.show();
        });
    }

    /// Wires the OS integrations (they need the media hub); called once the core is up.
    fn install_platform(&self, state: Arc<AppState>) {
        let this = self.clone();
        self.rt.spawn(async move {
            if crate::uiprefs::UiPrefs::load().global_shortcuts {
                this.set_global_shortcuts(true);
            }
            #[cfg(target_os = "linux")]
            {
                let sink = crate::platform::mpris::start(this.control_fn(), this.position_fn());
                state.media.set_sink(sink);
                match crate::platform::tray::start(this.control_fn()).await {
                    Some(handle) => *this.shared.tray.lock().await = Some(handle),
                    // Started hidden for the tray, and there is none: show the window.
                    // Read here, not from a flag bootstrap sets: a tray that fails fast
                    // could otherwise look before it is set and leave no window at all.
                    None if crate::uiprefs::UiPrefs::load().start_minimized => {
                        this.ui(|w| {
                            let _ = w.show();
                            crate::window_state::after_first_show(
                                w.window(),
                                slate_core::window_state::Which::Main,
                            );
                        });
                    }
                    None => {}
                }
            }
            #[cfg(windows)]
            {
                // SMTC needs the window handle; `bootstrap` records it on show.
                // `start` waits up to 5 s for the controls' thread: not on a runtime worker.
                let ctl = this.control_fn();
                let started =
                    tokio::task::spawn_blocking(move || crate::platform::win_smtc::start(ctl))
                        .await;
                if let Ok(Some(sink)) = started {
                    state.media.set_sink(sink);
                }
            }
            #[cfg(not(any(target_os = "linux", windows)))]
            let _ = state;
        });
    }

    /// Turns the system-wide shortcuts on or off (Settings → General).
    pub fn set_global_shortcuts(&self, enabled: bool) {
        #[cfg(target_os = "linux")]
        if let Ok(mut task) = self.shared.global_keys.lock() {
            if let Some(t) = task.take() {
                t.abort(); // drops the portal session, releasing the shortcuts
            }
            if enabled {
                *task = Some(
                    self.rt
                        .spawn(crate::platform::global_keys::portal::run(self.control_fn())),
                );
            }
        }
        #[cfg(windows)]
        {
            let control = self.control_fn();
            self.ui(move |_| crate::platform::global_keys::hotkeys::set(enabled, control));
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = enabled;
    }

    /// Close button: hide to the tray when enabled and present, else quit.
    pub fn close_requested(&self) -> slint::CloseRequestResponse {
        let to_tray = self
            .state()
            .is_some_and(|s| s.minimize_to_tray.load(Ordering::Relaxed))
            && self.tray_present();
        if !to_tray {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    }

    fn tray_present(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.shared
                .tray
                .try_lock()
                .map(|g| g.is_some())
                .unwrap_or(false)
        }
        #[cfg(windows)]
        {
            crate::platform::win_tray::present()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            false
        }
    }

    /// Stops audio and flushes the queue; called once on shutdown.
    pub fn shutdown(&self) {
        crate::tags::flush();
        if let Some(state) = self.state() {
            crate::device_memory::flush(&state);
            if self.shared.has_track.load(Ordering::Relaxed) {
                crate::resume::leave_at_quit(
                    &state,
                    self.shared.current_id.load(Ordering::Relaxed),
                    self.shared.duration(),
                    f32::from_bits(self.shared.position.load(Ordering::Relaxed)),
                );
            }
        }
        let this = self.clone();
        self.rt.block_on(async move {
            this.save_now().await;
            if let Some(state) = this.state() {
                let _ = playback::stop_track(&state).await;
            }
        });
    }
}

/// Whether a track of `duration` seconds that ended at `pos` was cut short. The margin allows
/// for the half-second poll and for metadata that is a little off.
fn broke_off_early(pos: f32, duration: f32) -> bool {
    pos > 1.0 && duration - pos > 15.0
}

/// What the user reads for an `audio-error` event.
fn audio_error_text(kind: &str, detail: Option<&str>) -> String {
    let detail = detail.map(str::trim).filter(|d| !d.is_empty());
    match kind {
        "device_busy" => "The audio device is in use by another application. Close it, or turn \
                          off exclusive mode."
            .into(),
        "format_unsupported" => "The audio device does not accept this stream as it is. Turn off \
                                 bit-perfect mode to let Slate convert it."
            .into(),
        // The core's message here is already written for people.
        "format_change_failed" => detail
            .unwrap_or("The audio device could not switch to this track's format.")
            .into(),
        "interrupted" => "The stream was interrupted. Press Play to go on from there.".into(),
        "device_disconnected" => "The audio device was disconnected.".into(),
        "device_changed" => "The audio device changed; playback stopped.".into(),
        _ => match detail {
            Some(d) => format!("Playback failed: {d}"),
            None => "Playback failed.".into(),
        },
    }
}

#[cfg(test)]
mod audio_error_tests {
    use super::{audio_error_text, broke_off_early};

    #[test]
    fn a_stream_cut_short_is_not_a_finished_track() {
        assert!(broke_off_early(60.0, 240.0));
        assert!(!broke_off_early(239.0, 240.0));
        assert!(!broke_off_early(0.0, 240.0));
        assert!(!broke_off_early(60.0, 0.0));
    }

    #[test]
    fn every_kind_reads_as_a_sentence() {
        assert!(audio_error_text("device_busy", Some("EBUSY"))
            .contains("in use by another application"));
        assert!(audio_error_text("format_unsupported", None).contains("bit-perfect"));
        assert_eq!(
            audio_error_text(
                "format_change_failed",
                Some("DAC doesn't support 352.8kHz — turn off bit-perfect mode for compatibility")
            ),
            "DAC doesn't support 352.8kHz — turn off bit-perfect mode for compatibility"
        );
        assert_eq!(
            audio_error_text("playback_error", Some("Could not read")),
            "Playback failed: Could not read"
        );
        assert_eq!(audio_error_text("something_new", None), "Playback failed.");
        for k in [
            "device_busy",
            "format_unsupported",
            "format_change_failed",
            "device_disconnected",
            "device_changed",
            "playback_error",
        ] {
            assert!(
                !audio_error_text(k, None).contains('_'),
                "{k} leaks its identifier"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn starting_playback_wakes_a_parked_ticker_and_stopping_does_not() {
        let shared = Arc::new(Shared::default());
        let woke = Arc::new(AtomicBool::new(false));
        let waiter = {
            let (shared, woke) = (Arc::clone(&shared), Arc::clone(&woke));
            tokio::spawn(async move {
                shared.playing_changed.notified().await;
                woke.store(true, Ordering::SeqCst);
            })
        };
        shared.set_playing(false);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!woke.load(Ordering::SeqCst));
        shared.set_playing(true);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("woken")
            .expect("join");
        assert!(woke.load(Ordering::SeqCst));
        assert!(shared.playing.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn a_start_before_the_ticker_parks_is_not_lost() {
        let shared = Shared::default();
        shared.set_playing(true);
        tokio::time::timeout(Duration::from_secs(2), shared.playing_changed.notified())
            .await
            .expect("stored permit");
    }
}

/// Volume after `notches` scroll steps of 5 %, kept in 0..=1.
/// The level "Start at half volume" opens at.
pub(crate) const START_VOLUME: f32 = 0.5;

pub(crate) fn volume_after_steps(level: f32, notches: i32) -> f32 {
    // Round to the step grid so repeated scrolling does not drift (0.1 + 0.05 + ...).
    (((level + notches as f32 * 0.05) * 100.0).round() / 100.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod volume_step_tests {
    use super::volume_after_steps;

    #[test]
    fn scrolling_moves_five_percent_and_stops_at_the_ends() {
        assert_eq!(volume_after_steps(0.50, 1), 0.55);
        assert_eq!(volume_after_steps(0.50, -2), 0.40);
        assert_eq!(volume_after_steps(0.98, 1), 1.0);
        assert_eq!(volume_after_steps(0.02, -1), 0.0);
    }
}
