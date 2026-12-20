//! Windows: `SetThreadExecutionState` on a thread of our own. The flags hold
//! only while the thread that set them is alive, so setting and clearing must
//! both happen on one long-lived thread, not on whichever tokio worker runs
//! `set`.

use std::sync::mpsc;

use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

pub struct WinInhibitor {
    tx: Option<mpsc::Sender<(bool, bool)>>,
}

impl WinInhibitor {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<(bool, bool)>();
        let spawned = std::thread::Builder::new()
            .name("slate-power".into())
            .spawn(move || {
                for (awake, screen) in rx {
                    let mut flags = ES_CONTINUOUS;
                    if awake || screen {
                        flags |= ES_SYSTEM_REQUIRED;
                    }
                    if screen {
                        flags |= ES_DISPLAY_REQUIRED;
                    }
                    // SAFETY: plain Win32 call taking flag bits; no pointers.
                    if unsafe { SetThreadExecutionState(flags) } == 0 {
                        log::warn!("SetThreadExecutionState({flags:#x}) failed");
                    } else {
                        log::info!("sleep inhibited: {awake}, screen kept on: {screen}");
                    }
                }
            });
        if let Err(e) = &spawned {
            log::warn!("idle inhibit unavailable: {e}");
        }
        Self {
            tx: spawned.ok().map(|_| tx),
        }
    }

    pub fn set(&self, awake: bool, screen: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send((awake, screen));
        }
    }
}
