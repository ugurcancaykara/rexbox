//! The app's commands, and showing and hiding the panel.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, AssetSource, AsyncApp, Bounds, DisplayId, Entity, Pixels, Point, SharedString, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, point, prelude::*, px, size,
};

use futures::channel::mpsc::UnboundedSender;

use crate::{client::*, library::*, mac::*, panel::*, player::*, tray::*};

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "icons/play.svg" => include_bytes!("../icons/play.svg"),
            "icons/pause.svg" => include_bytes!("../icons/pause.svg"),
            "icons/next.svg" => include_bytes!("../icons/next.svg"),
            "icons/prev.svg" => include_bytes!("../icons/prev.svg"),
            "icons/list.svg" => include_bytes!("../icons/list.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

pub struct State {
    pub player: Entity<Player>,
    pub window: Option<WindowHandle<PanelView>>,
    /// Where the panel was: its distance from the top right corner of its screen's visible area.
    pub offset: Rc<Cell<Point<Pixels>>>,
    /// The app the panel was opened from, normally Rex. The panel hides while another app is in front, as
    /// Apple's HIG asks of panels. None keeps it up.
    pub owner: Option<i32>,
    /// Whether the panel is hidden because another app is in front.
    pub away: bool,
    /// The app that gets the keys back when the panel lets go of them.
    pub return_to: Rc<Cell<Option<i32>>>,
    /// Requests from the panel that need the app, such as opening the folder chooser.
    pub requests: UnboundedSender<TrayAction>,
    /// The key Rex binds to `toggle`, set by the `key` command.
    pub toggle_key: Rc<RefCell<Option<Chord>>>,
}

pub type Shared = Rc<RefCell<State>>;

/// The panel opens this far in from the top right corner of the screen until it's moved.
pub const OFFSET: Point<Pixels> = point(px(12.), px(12.));

/// Remembers where the panel is relative to its screen, so it opens at the same spot on whichever screen
/// Rex is on.
pub fn remember_offset(offset: &Cell<Point<Pixels>>, window: &Window, cx: &App) {
    let Some(display) = window.display(cx) else { return };
    let (area, bounds) = (display.visible_bounds(), window.bounds());
    offset.set(point(area.right() - bounds.right(), bounds.top() - area.top()));
}

pub fn open_panel(state: &Shared, cx: &App) -> Option<WindowHandle<PanelView>> {
    let handle = state.borrow().window?;
    cx.windows().iter().any(|w| w.window_id() == handle.window_id()).then_some(handle)
}

/// Shows the panel. With `follow`, it hides while another app is in front of the current one. With `keys`,
/// it takes the keys, and gives them back to that app on esc, on enter in the list, or when it hides.
pub async fn show(state: &Shared, follow: bool, keys: bool, cx: &mut AsyncApp) -> String {
    let ours = std::process::id() as i32;
    {
        let mut state = state.borrow_mut();
        let front = frontmost_app().filter(|&pid| pid != ours);
        if front.is_some() {
            state.return_to.set(front);
        }
        // After the folder chooser this app is in front, so the panel follows the app from before.
        state.owner = if follow { front.or(state.return_to.get()) } else { None };
        state.away = false;
    }
    if let Some(handle) = cx.update(|cx| open_panel(state, cx)) {
        let _ = handle.update(cx, |_, window, _| {
            if let Some(native) = native_window(window) {
                set_shown(&native, true);
                if keys {
                    take_keys(&native);
                }
            }
        });
        return "shown".into();
    }
    let (player, offset, return_to, requests, toggle_key) = {
        let state = state.borrow();
        (
            state.player.clone(),
            state.offset.clone(),
            state.return_to.clone(),
            state.requests.clone(),
            state.toggle_key.clone(),
        )
    };
    // The screen with the front window of the app the panel opens from, normally Rex.
    let display = cx.update(|cx| {
        let id = return_to.get().and_then(display_of_app);
        id.and_then(|id| cx.find_display(DisplayId::new(id.into()))).or_else(|| cx.primary_display())
    });
    let Some(display) = display else {
        return "error: no display".into();
    };
    let area = display.visible_bounds();
    let panel = size(px(PANEL_WIDTH), px(PANEL_HEIGHT));
    // Clamped, so a spot remembered on a bigger screen stays on this one.
    let at = point(
        (area.right() - panel.width - offset.get().x).min(area.right() - panel.width).max(area.left()),
        (area.top() + offset.get().y).min(area.bottom() - panel.height).max(area.top()),
    );
    // PopUp makes a non-activating panel, so showing it leaves Rex active.
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(at, panel))),
        display_id: Some(display.id()),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    let opened = cx
        .open_window(options, move |window, cx| {
            cx.new(|cx| PanelView::new(player, offset, return_to, requests, toggle_key, window, cx))
        })
        .await;
    match opened {
        Ok(handle) => {
            let _ = handle.update(cx, |_, window, _| {
                if let Some(native) = native_window(window) {
                    make_controls_remote(&native);
                    set_shown(&native, true);
                    if keys {
                        take_keys(&native);
                    }
                }
            });
            state.borrow_mut().window = Some(handle);
            "shown".into()
        }
        Err(err) => format!("error: {err:#}"),
    }
}

pub fn hide(state: &Shared, cx: &mut AsyncApp) {
    let handle = state.borrow_mut().window.take();
    let offset = state.borrow().offset.clone();
    let player = state.borrow().player.clone();
    state.borrow_mut().away = false;
    cx.update(|cx| {
        player.update(cx, |p, _| {
            p.list_open = false;
            p.search(None);
        })
    });
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, cx| {
            remember_offset(&offset, window, cx);
            window.remove_window();
        });
    }
    give_keys_to_return_app(&state.borrow().return_to);
}

/// Asks for music folders in the folder chooser, adds them, and opens the list of playlists with the keys.
/// The first press of the key, before any music folder is set, ends up here.
pub async fn add_music_folders(state: &Shared, cx: &mut AsyncApp) {
    let ours = std::process::id() as i32;
    if let Some(front) = frontmost_app().filter(|&pid| pid != ours) {
        state.borrow().return_to.set(Some(front));
    }
    come_forward();
    let (chosen_tx, chosen_rx) = futures::channel::oneshot::channel();
    choose_music_folders(move |folders| {
        let _ = chosen_tx.send(folders);
    });
    let chosen = chosen_rx.await.unwrap_or_default();
    if chosen.is_empty() {
        // Cancelled, so the keys go back.
        match cx.update(|cx| open_panel(state, cx)) {
            Some(handle) => {
                let _ = handle.update(cx, |_, window, _| {
                    if let Some(native) = native_window(window) {
                        take_keys(&native);
                    }
                });
            }
            None => give_keys_to_return_app(&state.borrow().return_to),
        }
        return;
    }
    add_and_list(state, chosen, cx).await;
}

/// Adds `chosen` as music folders and opens the list of playlists with the keys, on the first playlist of
/// the first folder added.
pub async fn add_and_list(state: &Shared, chosen: Vec<PathBuf>, cx: &mut AsyncApp) {
    // Adding a folder walks it for songs, so it runs off the main thread.
    let (notes, first) = cx
        .background_executor()
        .spawn(async move {
            let mut notes = Vec::new();
            let mut first = None;
            for folder in &chosen {
                match Settings::add_folder(folder) {
                    Ok(note) => {
                        first = first.or_else(|| folder.canonicalize().ok());
                        notes.push(note);
                    }
                    Err(err) => notes.push(err),
                }
            }
            (notes, first)
        })
        .await;
    let note = notes.join(" · ");
    log(format_args!("music folders chosen: {note}"));
    let player = state.borrow().player.clone();
    cx.update(|cx| {
        player.update(cx, |p, cx| {
            p.library = None;
            p.focus_folder = first;
            p.refresh_library(cx);
        })
    });
    show(state, true, true, cx).await;
    if let Some(handle) = cx.update(|cx| open_panel(state, cx)) {
        let _ = handle.update(cx, |view, window, cx| {
            view.set_list_open(true, window, cx);
            view.player.update(cx, |p, cx| {
                p.set_tab(Tab::Playlists);
                cx.notify();
            });
            view.show_notice(note, cx);
        });
    }
}

/// Hands the front back to the app the keys came from, if this app has it.
pub fn give_keys_to_return_app(return_to: &Cell<Option<i32>>) {
    if app_is_active()
        && let Some(pid) = return_to.get()
    {
        give_front_to(pid);
    }
}

/// Hides the panel while another app is in front of its owner, and shows it again when the owner is back.
/// Runs four times a second.
pub fn follow_owner(state: &Shared, cx: &mut AsyncApp) {
    let Some(owner) = state.borrow().owner else { return };
    let Some(handle) = cx.update(|cx| open_panel(state, cx)) else { return };
    let front = frontmost_app();
    // Stay up while files are dragged, so they can be dropped on the panel.
    let away = front.is_some_and(|pid| pid != owner && pid != std::process::id() as i32) && !dragging_files();
    if away == state.borrow().away {
        return;
    }
    state.borrow_mut().away = away;
    let _ = handle.update(cx, |_, window, _| {
        if let Some(native) = native_window(window) {
            set_shown(&native, !away);
        }
    });
}

pub fn quit(cx: &mut AsyncApp) {
    let _ = std::fs::remove_file(socket_path());
    // Wait a moment so the reply gets out first.
    cx.spawn(async |cx| {
        cx.background_executor().timer(Duration::from_millis(100)).await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

pub async fn handle(line: &str, state: &Shared, cx: &mut AsyncApp) -> String {
    let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
    let player = state.borrow().player.clone();
    let run = |cx: &mut AsyncApp, action: fn(&mut Player)| {
        cx.update(|cx| {
            player.update(cx, |p, cx| {
                action(p);
                cx.notify();
                p.status()
            })
        })
    };
    match command {
        "toggle" => {
            let shown = cx.update(|cx| open_panel(state, cx)).is_some() && !state.borrow().away;
            if shown {
                hide(state, cx);
                "hidden".into()
            } else {
                show(state, true, true, cx).await
            }
        }
        // Used after a playlist is chosen in the palette, so the keys stay in Rex.
        "show" => show(state, true, false, cx).await,
        "browse" => {
            let shown = show(state, true, true, cx).await;
            if let Some(handle) = cx.update(|cx| open_panel(state, cx)) {
                let _ = handle.update(cx, |view, window, cx| view.set_list_open(true, window, cx));
            }
            shown
        }
        "hide" => {
            hide(state, cx);
            "hidden".into()
        }
        "key" => {
            let chord = Chord::parse(argument);
            let reply = if chord.is_some() { "ok".into() } else { format!("ok, but the panel can't match {argument}") };
            *state.borrow().toggle_key.borrow_mut() = chord;
            reply
        }
        // Replies right away, since the chooser stays open as long as the person needs.
        "add-folder" => {
            let state = state.clone();
            cx.spawn(async move |cx| add_music_folders(&state, cx).await).detach();
            "asking".into()
        }
        "play" => {
            // The output starts opening at launch. Wait for it, within the 8 s the socket waits for a reply.
            let started = Instant::now();
            while !cx.update(|cx| player.update(cx, |p, _| p.output_ready()))
                && started.elapsed() < Duration::from_secs(7)
            {
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            // Listed off the main thread, since the first read of ~/Desktop or ~/Documents can wait on
            // macOS's permission prompt.
            let dir = PathBuf::from(argument);
            let list = {
                let dir = dir.clone();
                cx.background_executor().spawn(async move { songs(&dir) }).await
            };
            cx.update(|cx| {
                player.update(cx, |p, cx| {
                    let played = p.play_songs(&dir, list);
                    cx.notify();
                    match played {
                        Ok(()) => "playing".into(),
                        Err(err) => format!("error: {err}"),
                    }
                })
            })
        }
        "pause" => run(cx, Player::pause),
        "resume" => run(cx, Player::resume),
        "next" => run(cx, Player::next),
        "prev" => run(cx, Player::prev),
        "stop" => {
            run(cx, Player::stop);
            hide(state, cx);
            "stopped".into()
        }
        "status" => cx.update(|cx| player.read(cx).status()),
        // For testing by hand. AppKit's key state doesn't always match where the keys really go.
        "debug" => {
            let (owner, away) = (state.borrow().owner, state.borrow().away);
            match cx.update(|cx| open_panel(state, cx)) {
                Some(handle) => handle
                    .update(cx, |_, window, _| {
                        let keys = native_window(window).is_some_and(|native| has_keys(&native));
                        format!("panel shown, has keys: {keys}, follows: {owner:?}, away: {away}")
                    })
                    .unwrap_or_else(|_| "panel closing".into()),
                None => "panel hidden".into(),
            }
        }
        // Does what choosing DIR in the folder chooser does.
        "debug-add" => {
            add_and_list(state, vec![PathBuf::from(argument)], cx).await;
            "added".into()
        }
        // Does what locking the screen does.
        "debug-lock" => run(cx, |p| p.pause_for("a test lock")),
        "quit" => {
            quit(cx);
            "bye".into()
        }
        _ => format!("error: unknown command {command}"),
    }
}
