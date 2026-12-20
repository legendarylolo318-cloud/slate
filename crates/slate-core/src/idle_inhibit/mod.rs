//! Cross-display-server idle/screen-blanking inhibition.
//!
//! Probes the active display server and runs every applicable layer additively:
//! Wayland native (zwp_idle_inhibit), X11 native (screensaver+DPMS), D-Bus
//! (ScreenSaver/GNOME/login1), and the XDG portal as a last-resort fallback.

#[cfg(target_os = "linux")]
mod dbus;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    Wayland,
    X11,
    Unknown,
}

impl DisplayServer {
    /// Detect from the environment. Wayland wins if WAYLAND_DISPLAY is set
    /// (apps can have both set under Xwayland).
    pub fn detect() -> Self {
        Self::detect_from(
            std::env::var_os("WAYLAND_DISPLAY").is_some(),
            std::env::var_os("DISPLAY").is_some(),
        )
    }

    fn detect_from(wayland: bool, x11: bool) -> Self {
        if wayland {
            DisplayServer::Wayland
        } else if x11 {
            DisplayServer::X11
        } else {
            DisplayServer::Unknown
        }
    }
}

pub struct IdleInhibitor {
    /// The computer is kept from suspending.
    awake: bool,
    /// The screen is kept on as well.
    active: bool,
    #[cfg(target_os = "linux")]
    dbus: dbus::DbusInhibitor,
    #[cfg(target_os = "linux")]
    x11: Option<x11::X11Inhibitor>,
    #[cfg(windows)]
    win: windows::WinInhibitor,
}

impl IdleInhibitor {
    pub fn new() -> Self {
        Self {
            awake: false,
            active: false,
            #[cfg(target_os = "linux")]
            dbus: dbus::DbusInhibitor::new(),
            #[cfg(target_os = "linux")]
            x11: None,
            #[cfg(windows)]
            win: windows::WinInhibitor::new(),
        }
    }

    /// `awake` keeps the computer from suspending, `screen` also keeps the display on.
    #[cfg(target_os = "linux")]
    pub async fn set(&mut self, awake: bool, screen: bool) {
        if awake != self.awake {
            self.awake = awake;
            if awake {
                self.dbus.hold_awake().await;
            } else {
                self.dbus.release_awake().await;
            }
        }
        if screen {
            self.inhibit().await;
        } else {
            self.uninhibit().await;
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub async fn set(&mut self, awake: bool, screen: bool) {
        if (awake, screen) == (self.awake, self.active) {
            return;
        }
        (self.awake, self.active) = (awake, screen);
        #[cfg(windows)]
        self.win.set(awake, screen);
    }

    /// Runs every applicable layer for the detected display server — no short-circuit.
    #[cfg(target_os = "linux")]
    async fn inhibit(&mut self) {
        if self.active {
            return;
        }
        self.active = true;

        let server = DisplayServer::detect();
        log::info!("idle inhibit requested (display server: {server:?})");

        // Layer 1: display-server native.
        match server {
            // Native zwp_idle_inhibit needs the toolkit's wl_surface; the D-Bus and
            // portal layers below cover Wayland until the app layer can supply one.
            DisplayServer::Wayland => {}
            DisplayServer::X11 => {
                self.x11 = x11::X11Inhibitor::start();
            }
            DisplayServer::Unknown => {}
        }

        // Layer 2: D-Bus session (KDE/GNOME screen-off) — always attempt; harmless
        // where unsupported. Returns whether a screen-keeping inhibition landed.
        let dbus_screen = self.dbus.inhibit_screen().await;

        // Layer 3: D-Bus system suspend (logind) — always attempt.
        self.dbus.inhibit_sleep().await;

        // Layer 4: portal fallback — only if NOTHING screen-keeping succeeded.
        let native_screen = self.x11.is_some();
        if !native_screen && !dbus_screen {
            log::warn!("no native/D-Bus screen inhibition succeeded; trying portal");
            self.dbus.inhibit_portal().await;
        }
    }

    #[cfg(target_os = "linux")]
    async fn uninhibit(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;

        if let Some(mut x) = self.x11.take() {
            x.stop();
        }
        self.dbus.release().await;
        log::info!("idle inhibit released");
    }
}

impl Default for IdleInhibitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::DisplayServer;

    #[test]
    fn wayland_wins_when_both_set() {
        assert_eq!(
            DisplayServer::detect_from(true, true),
            DisplayServer::Wayland
        );
    }

    #[test]
    fn x11_when_only_display_set() {
        assert_eq!(DisplayServer::detect_from(false, true), DisplayServer::X11);
    }

    #[test]
    fn wayland_when_only_wayland_set() {
        assert_eq!(
            DisplayServer::detect_from(true, false),
            DisplayServer::Wayland
        );
    }

    #[test]
    fn unknown_when_neither_set() {
        assert_eq!(
            DisplayServer::detect_from(false, false),
            DisplayServer::Unknown
        );
    }
}
