//! The menu bar icon (the tray on Windows) and its menu.

use std::sync::Arc;

use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

use crate::player::*;

/// What the menu asks for. The panel sends `AddFolder` the same way.
#[derive(Clone, Copy)]
pub enum TrayAction {
    PlayPause,
    Next,
    Prev,
    Show,
    AddFolder,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    now_playing: MenuItem,
    play_pause: MenuItem,
    next: MenuItem,
    prev: MenuItem,
    shown: Option<(String, bool, bool)>,
}

impl Tray {
    /// Adds the icon. Runs on the main thread, after the app started. `send` gets the chosen items.
    pub fn new(send: impl Fn(TrayAction) + Send + Sync + 'static) -> Result<Self, String> {
        let now_playing = MenuItem::with_id("now", "Nothing playing", false, None);
        let play_pause = MenuItem::with_id("play", "Play", false, None);
        let next = MenuItem::with_id("next", "Next", false, None);
        let prev = MenuItem::with_id("prev", "Previous", false, None);
        let show = MenuItem::with_id("show", "Show Player", true, None);
        let add_folder = MenuItem::with_id("add-folder", "Add a Music Folder…", true, None);
        let quit = MenuItem::with_id("quit", "Quit Rexbox", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &now_playing,
            &PredefinedMenuItem::separator(),
            &play_pause,
            &next,
            &prev,
            &PredefinedMenuItem::separator(),
            &show,
            &add_folder,
            &quit,
        ])
        .map_err(|err| err.to_string())?;
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let action = match event.id.0.as_str() {
                "play" => TrayAction::PlayPause,
                "next" => TrayAction::Next,
                "prev" => TrayAction::Prev,
                "show" => TrayAction::Show,
                "add-folder" => TrayAction::AddFolder,
                "quit" => TrayAction::Quit,
                _ => return,
            };
            send(action);
        })));
        let icon = Icon::from_rgba_with_scale(note_icon(36), 36, 36, 2.).map_err(|err| err.to_string())?;
        let builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Rexbox");
        // A template image: macOS draws only its shape, in the menu bar's color.
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        let tray = builder.build().map_err(|err| err.to_string())?;
        Ok(Self { _icon: tray, now_playing, play_pause, next, prev, shown: None })
    }

    /// Shows what the player is doing, changing the menu only when that changed.
    pub fn update(&mut self, player: &Player) {
        let stopped = player.stopped();
        let title = if stopped {
            "Nothing playing".to_string()
        } else if player.track.artist.is_empty() {
            player.track.title.clone()
        } else {
            format!("{} – {}", player.track.title, player.track.artist)
        };
        let state = (title, player.playing(), stopped);
        if self.shown.as_ref() == Some(&state) {
            return;
        }
        self.now_playing.set_text(&state.0);
        self.play_pause.set_text(if state.1 { "Pause" } else { "Play" });
        for item in [&self.play_pause, &self.next, &self.prev] {
            item.set_enabled(!stopped);
        }
        self.shown = Some(state);
    }
}

/// An eighth note, black on clear and `size` pixels square. As a template image, macOS recolors it for the
/// menu bar. It's drawn in code so a Windows build can use it too.
fn note_icon(size: u32) -> Vec<u8> {
    let scale = size as f32 / 36.;
    let inside = |x: f32, y: f32| -> bool {
        let (x, y) = (x / scale, y / scale);
        // The head: a tilted oval.
        let (dx, dy) = (x - 13., y - 27.);
        let (sin, cos) = (-0.4f32).sin_cos();
        let (u, v) = (dx * cos - dy * sin, dx * sin + dy * cos);
        if (u / 7.).powi(2) + (v / 4.8).powi(2) <= 1. {
            return true;
        }
        // The stem, up from the head's right side.
        if (17.8..=20.4).contains(&x) && (4.5..=26.).contains(&y) {
            return true;
        }
        // The flag: two strokes from the top of the stem, out and then down.
        let stroke = |(ax, ay): (f32, f32), (bx, by): (f32, f32), width: f32| {
            let (vx, vy) = (bx - ax, by - ay);
            let t = (((x - ax) * vx + (y - ay) * vy) / (vx * vx + vy * vy)).clamp(0., 1.);
            let (px, py) = (ax + t * vx - x, ay + t * vy - y);
            px * px + py * py <= width * width
        };
        stroke((19.5, 5.5), (27., 12.5), 1.6) || stroke((27., 12.5), (26.5, 20.), 1.4)
    };
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for row in 0..size {
        for column in 0..size {
            // Sixteen samples a pixel, for smooth edges.
            let covered = (0..16)
                .filter(|i| {
                    inside(column as f32 + (i % 4) as f32 / 4. + 0.125, row as f32 + (i / 4) as f32 / 4. + 0.125)
                })
                .count();
            rgba.extend_from_slice(&[0, 0, 0, (covered * 255 / 16) as u8]);
        }
    }
    rgba
}
