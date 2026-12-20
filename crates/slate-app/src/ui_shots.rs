//! Screenshots of the real window, rendered offscreen with the software renderer, at several
//! window sizes and scale factors. Run on demand:
//!
//! ```text
//! SLATE_SHOTS=settings cargo test -p slate --release ui_shots -- --ignored --nocapture
//! ```
//!
//! PNGs land in `target/ui-shots` (or `$SLATE_SHOTS_DIR`), named `<page>-<w>x<h>@<scale>.png`
//! with the logical window size.

use std::rc::Rc;

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize};

use crate::bootstrap::{AppWindow, Screen, SettingsState};

/// Logical window sizes: full HD maximised, half of a 1920 screen, a small window, the
/// narrowest that still shows the sidebar, and phone-like narrow.
const SIZES: &[(u32, u32)] = &[
    (1880, 1000),
    (960, 1000),
    (800, 640),
    (640, 600),
    (480, 720),
];
const SCALES: &[f32] = &[1.0, 1.5, 2.0];

struct Offscreen(Rc<MinimalSoftwareWindow>);

/// Offscreen time, in milliseconds: moved forward before each capture so animations finish.
static CLOCK_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }

    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::from_millis(CLOCK_MS.load(std::sync::atomic::Ordering::Relaxed))
    }
}

/// Lets every running animation and timer finish.
fn settle() {
    for _ in 0..4 {
        CLOCK_MS.fetch_add(1000, std::sync::atomic::Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
    }
}

fn save(window: &MinimalSoftwareWindow, w: u32, h: u32, path: &std::path::Path) {
    let mut buf = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
    settle();
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.render(&mut buf, w as usize);
    });
    let bytes: Vec<u8> = buf
        .iter()
        .flat_map(|p| [p.red, p.green, p.blue, 255])
        .collect();
    if let Some(img) = image::RgbaImage::from_raw(w, h, bytes) {
        if let Err(e) = img.save(path) {
            eprintln!("{}: {e}", path.display());
        }
    }
}

/// Moves the pointer onto the play button of an album card in the real window. The button lies
/// over the card and used to hide as soon as it took the hover, then come back: a flicker.
/// On demand only because the platform can be set once per test process.
#[test]
#[ignore = "sets the Slint platform; run on demand"]
fn card_play_button_stays_under_the_pointer() {
    use slint::{LogicalPosition, ModelRc, VecModel};
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Offscreen(window.clone()))).expect("platform");
    let app = AppWindow::new().expect("window");
    app.set_screen(Screen::Main);
    app.set_view("cards".into());
    let card = crate::bootstrap::CardItem {
        kind: "album".into(),
        title: "Album".into(),
        ..Default::default()
    };
    app.set_card_rows(ModelRc::new(VecModel::from(vec![
        // The page header, then one row of the grid.
        crate::bootstrap::CardRow::default(),
        crate::bootstrap::CardRow {
            kind: 3,
            cards: ModelRc::new(VecModel::from(vec![card])),
            ..Default::default()
        },
    ])));
    app.show().expect("show");
    let (w, h) = (1300u32, 800u32);
    window.set_size(PhysicalSize::new(w, h));
    settle();
    let accent = app.global::<crate::bootstrap::Theme>().get_accent();
    let shot = || {
        let mut buf = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, w as usize);
        });
        buf
    };
    let move_to = |x: f32, y: f32| {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    };
    let near = |p: &PremultipliedRgbaColor| {
        let d = |a: u8, b: u8| a.abs_diff(b) < 70;
        d(p.red, accent.red()) && d(p.green, accent.green()) && d(p.blue, accent.blue())
    };
    // Finds the button: the accent pixels that appear when the pointer is over the card.
    move_to(1.0, 1.0);
    let before = shot();
    let mut button = None;
    'find: for y in (80..700).step_by(20) {
        for x in (260..700).step_by(20) {
            move_to(x as f32, y as f32);
            let after = shot();
            let new: Vec<usize> = (0..after.len())
                .filter(|&i| near(&after[i]) && !near(&before[i]))
                .collect();
            if new.len() > 600 {
                let mid = new.len() as u32;
                let (sx, sy) = new.iter().fold((0u64, 0u64), |(a, b), &i| {
                    (a + (i as u32 % w) as u64, b + (i as u32 / w) as u64)
                });
                button = Some(((sx / mid as u64) as f32, (sy / mid as u64) as f32));
                break 'find;
            }
        }
    }
    let (bx, by) = button.expect("the play button shows when the card is hovered");
    // Along the button, one pixel at a time: visible in every frame.
    for step in 0..12 {
        move_to(bx - 6.0 + step as f32, by);
        let frame = shot();
        let lit = (0..frame.len())
            .filter(|&i| near(&frame[i]) && !near(&before[i]))
            .count();
        assert!(
            lit > 600,
            "step {step}: the play button is gone ({lit} pixels)"
        );
    }
}

#[test]
#[ignore = "writes screenshots; run on demand"]
fn ui_shots() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    if slint::platform::set_platform(Box::new(Offscreen(window.clone()))).is_err() {
        return;
    }
    let Ok(app) = AppWindow::new() else { return };
    let dir = std::env::var_os("SLATE_SHOTS_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-shots")
        });
    let _ = std::fs::create_dir_all(&dir);
    let which = std::env::var("SLATE_SHOTS").unwrap_or_else(|_| "settings".into());
    // `strip`: the compact now-playing strip (the offscreen platform has one window, so it
    // is shown in place of the main one).
    if which == "strip" {
        let Ok(strip) = crate::bootstrap::StripWindow::new() else {
            return;
        };
        strip.set_track_title("Essential Mix – a very long live set title".into());
        strip.set_track_artist("Sample artist".into());
        strip.set_has_track(true);
        strip.set_playing(true);
        strip.set_progress(0.35);
        let _ = strip.show();
        for &scale in SCALES {
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            let (w, h) = ((380.0 * scale) as u32, (46.0 * scale) as u32);
            window.set_size(PhysicalSize::new(w, h));
            save(
                &window,
                w,
                h,
                &dir.join(format!("strip-380x46@{scale}.png")),
            );
        }
        return;
    }
    app.set_screen(Screen::Main);
    let _ = app.show();
    // `SLATE_SHOTS_ERROR`: the error bar with that text.
    if let Ok(e) = std::env::var("SLATE_SHOTS_ERROR") {
        app.set_error(e.into());
    }
    // `dialog-<kind>`: that dialog over the home page, with two sample entries.
    if let Some(kind) = which.strip_prefix("dialog-") {
        app.set_view("home".into());
        let choices: Vec<crate::bootstrap::Choice> = [
            "Friday night",
            "A much longer snapshot name that has to elide",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| crate::bootstrap::Choice {
            title: (*t).into(),
            id: i.to_string().into(),
        })
        .collect();
        app.set_dialog_choices(slint::ModelRc::new(slint::VecModel::from(choices.clone())));
        // The Tags dialog lists the targets' current tags too.
        app.set_dialog_tags(slint::ModelRc::new(slint::VecModel::from(choices)));
        app.set_dialog_count(3);
        app.set_dialog_text("Queue – 2026-11-05".into());
        app.set_dialog_kind(kind.into());
        app.set_dialog_open(true);
    }
    // `player`: the home page with a track playing.
    if which == "player" {
        app.set_view("cards".into());
        app.set_has_track(true);
        app.set_playing(true);
        app.set_track_title("Sample title".into());
        app.set_track_artist("Sample artist".into());
        app.set_quality_text(
            std::env::var("SLATE_SHOTS_QUALITY")
                .unwrap_or_default()
                .into(),
        );
        app.set_position_text("1:11".into());
        app.set_duration_text("4:08".into());
        app.set_progress(0.3);
    }
    // `resume`: the player bar with a long track and its "Resume at" offer.
    if which == "resume" {
        app.set_view("home".into());
        app.set_has_track(true);
        app.set_track_title("Essential Mix – a very long live set title".into());
        app.set_track_artist("Sample artist".into());
        app.set_duration_text("2:03:41".into());
        app.set_position_text("0:00".into());
        app.set_resume_text("Resume at 47:12".into());
    }
    // `lyrics-full`: the full-screen lyrics over a gradient cover (`lyrics-full-plain`: unsynced).
    if which.starts_with("lyrics-full") {
        let lines: Vec<crate::bootstrap::LyricLine> = (0..14)
            .map(|i| crate::bootstrap::LyricLine {
                text: if i == 3 {
                    "A much longer line that has to wrap onto a second row when the window is narrow".into()
                } else {
                    format!("Sample lyric line number {i}").into()
                },
                active: i == 5,
            })
            .collect();
        app.set_lyric_lines(slint::ModelRc::new(slint::VecModel::from(lines)));
        app.set_lyrics_synced(which == "lyrics-full");
        app.set_lyric_current(5);
        app.set_track_title("Sample title".into());
        app.set_track_artist("Sample artist".into());
        let mut cover = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(320, 320);
        for (i, p) in cover.make_mut_slice().iter_mut().enumerate() {
            *p = slint::Rgba8Pixel {
                r: (i % 320 * 255 / 320) as u8,
                g: (i / 320 * 255 / 320) as u8,
                b: 160,
                a: 255,
            };
        }
        if let Some(b) = crate::lyrics_full::backdrop(&crate::imgcache::Pixels::Rgba(cover)) {
            app.set_lyrics_backdrop(slint::Image::from_rgba8(b));
        }
        // `SLATE_SHOTS_OVER_PLAYER`: opened (F11) from the full-screen player.
        if std::env::var_os("SLATE_SHOTS_OVER_PLAYER").is_some() {
            app.set_fullscreen(true);
        }
        app.set_lyrics_full(true);
    }
    // Settings tabs, or the plain track page.
    let pages: Vec<(String, Option<i32>)> = if which == "settings" {
        (0..9).map(|t| (format!("settings{t}"), Some(t))).collect()
    } else {
        vec![(which.clone(), None)]
    };
    for &scale in SCALES {
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        // `SLATE_SHOTS_SIZE=1000x2400`: one tall window, to see a whole page.
        let only: Option<(u32, u32)> = std::env::var("SLATE_SHOTS_SIZE").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        });
        let sizes: Vec<(u32, u32)> = only.map_or_else(|| SIZES.to_vec(), |o| vec![o]);
        for &(lw, lh) in &sizes {
            let (w, h) = ((lw as f32 * scale) as u32, (lh as f32 * scale) as u32);
            window.set_size(PhysicalSize::new(w, h));
            for (name, tab) in &pages {
                match tab {
                    Some(t) => {
                        app.set_view("settings".into());
                        app.global::<SettingsState>().set_tab(*t);
                    }
                    None if which.starts_with("dialog-")
                        || which.starts_with("lyrics-full")
                        || which == "resume"
                        || which == "player" => {}
                    None => app.set_view(which.as_str().into()),
                }
                save(
                    &window,
                    w,
                    h,
                    &dir.join(format!("{name}-{lw}x{lh}@{scale}.png")),
                );
            }
        }
    }
    eprintln!("screenshots in {}", dir.display());
}
