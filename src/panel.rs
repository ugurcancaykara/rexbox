//! The floating panel: the player and its list.
//!
//! Clicks on the buttons and rows leave the keys in Rex. Opening the panel with the key, or clicking
//! anywhere else on it, gives it the keys, and a thin border shows it has them. esc, or enter on a row,
//! gives them back.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use futures::channel::mpsc::UnboundedSender;

use gpui::{
    App, Entity, ExternalPaths, FocusHandle, FontWeight, HighlightStyle, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, Pixels, Point, ScrollStrategy, SharedString, StyledText, Subscription, Task,
    UniformListScrollHandle, Window, canvas, div, prelude::*, px, relative, rgb, rgba, svg, uniform_list,
};

use crate::{library::*, mac::*, player::*, tray::*};

pub const PANEL_WIDTH: f32 = 340.;
pub const PANEL_HEIGHT: f32 = 128.;
pub const LIST_HEIGHT: f32 = 300.;
const ROW_HEIGHT: f32 = 22.;
/// Rows that fit in the list, for ctrl+d and ctrl+u.
const VISIBLE_ROWS: usize = ((LIST_HEIGHT - 34.) / ROW_HEIGHT) as usize;
/// Holding l or h this long seeks instead of changing the song, SEEK_STEP at a time, every SEEK_EVERY.
const HOLD_DELAY: Duration = Duration::from_millis(300);
const SEEK_STEP: f64 = 5.;
const SEEK_EVERY: Duration = Duration::from_millis(150);

/// A key in Rex's syntax, such as "cmd+`" or "shift+ctrl+cmd+m". While the panel has the keys, Rex doesn't see
/// the key that toggles the panel, so the panel matches it itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Chord {
    key: String,
    modifiers: Modifiers,
}

impl Chord {
    /// None for keys the panel can't match: sequences ("ctrl+b>c") and physical keys ("[Backquote]").
    pub fn parse(text: &str) -> Option<Self> {
        if text.contains('>') || text.contains('[') {
            return None;
        }
        let (names, key) = match text.strip_suffix("++") {
            Some(names) => (names, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut modifiers = Modifiers::default();
        for name in names.split('+').filter(|name| !name.is_empty()) {
            match name.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "super" => modifiers.platform = true,
                "ctrl" | "control" => modifiers.control = true,
                "alt" | "opt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                _ => return None,
            }
        }
        let key = match key.to_ascii_lowercase().as_str() {
            "" => return None,
            "return" => "enter".to_string(),
            "esc" => "escape".to_string(),
            key => key.to_string(),
        };
        Some(Self { key, modifiers })
    }

    pub fn matches(&self, keystroke: &Keystroke) -> bool {
        let (a, b) = (&self.modifiers, &keystroke.modifiers);
        (a.platform, a.control, a.alt, a.shift) == (b.platform, b.control, b.alt, b.shift)
            && keystroke.key.eq_ignore_ascii_case(&self.key)
    }
}

/// A held l, h or arrow key. A tap changes the song when the key comes up, and a hold seeks.
pub struct Hold {
    key: String,
    forward: bool,
    count: usize,
    seeking: bool,
    _seek: Task<()>,
}

pub struct PanelView {
    pub player: Entity<Player>,
    pub focus: FocusHandle,
    pub origin: Rc<Cell<Option<Point<Pixels>>>>,
    /// The app that gets the keys back.
    pub return_to: Rc<Cell<Option<i32>>>,
    /// For asking the app for a music folder.
    pub requests: UnboundedSender<TrayAction>,
    pub toggle_key: Rc<RefCell<Option<Chord>>>,
    pub hold: Option<Hold>,
    pub scroll: UniformListScrollHandle,
    pub resizing: bool,
    /// A vim count being typed, like the 10 of 10j.
    pub count: Option<usize>,
    /// The first g of gg.
    pub pending_g: bool,
    /// A short message in place of the artist, such as why a dropped folder didn't play.
    pub notice: Option<SharedString>,
    pub _clear_notice: Option<Task<()>>,
    pub _observe: Subscription,
}

/// A transparent layer over a control that records where the control is, so a click on it doesn't take
/// the keys (see `mac.rs`).
fn control_marker() -> impl IntoElement {
    canvas(|bounds, _, _| add_control(bounds), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

impl PanelView {
    pub fn new(
        player: Entity<Player>,
        origin: Rc<Cell<Option<Point<Pixels>>>>,
        return_to: Rc<Cell<Option<i32>>>,
        requests: UnboundedSender<TrayAction>,
        toggle_key: Rc<RefCell<Option<Chord>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let _observe = cx.observe(&player, |_, _, cx| cx.notify());
        Self {
            player,
            focus,
            origin,
            return_to,
            requests,
            toggle_key,
            hold: None,
            scroll: UniformListScrollHandle::new(),
            resizing: false,
            count: None,
            pending_g: false,
            notice: None,
            _clear_notice: None,
            _observe,
        }
    }

    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hold = None;
        self.player.update(cx, |p, _| {
            p.list_open = false;
            p.search(None);
        });
        self.origin.set(Some(window.bounds().origin));
        window.remove_window();
        crate::app::give_keys_to_return_app(&self.return_to);
    }

    /// Gives the keys back to Rex and leaves the panel up. If this app took the front, Rex gets it back. If
    /// a click gave the panel the keys, the panel lets go of them.
    pub fn give_keys_back(&mut self, window: &mut Window) {
        self.count = None;
        self.pending_g = false;
        self.hold = None;
        if app_is_active()
            && let Some(pid) = self.return_to.get()
        {
            give_front_to(pid);
        } else if let Some(native) = native_window(window) {
            give_keys_back(&native);
        }
    }

    pub fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self._clear_notice = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |view, cx| {
                view.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens or closes the list. Presses while the panel is still growing or shrinking are ignored.
    pub fn toggle_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.player.read(cx).list_open;
        self.set_list_open(!open, window, cx);
    }

    pub fn set_list_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.resizing {
            return;
        }
        if open && !self.player.read(cx).list_open {
            self.player.update(cx, |p, cx| {
                p.open_list();
                p.refresh_library(cx);
                cx.notify();
            });
            self.scroll_to_selection(ScrollStrategy::Center, cx);
        }
        self.fit_to_list(window, cx, !open);
    }

    /// Grows the panel to fit the list, or shrinks it and then closes the list.
    pub fn fit_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>, closing: bool) {
        let Some(native) = native_window(window) else { return };
        let height = if closing { PANEL_HEIGHT } else { PANEL_HEIGHT + LIST_HEIGHT };
        if (native.frame().size.height - height as f64).abs() < 1. {
            return;
        }
        self.resizing = true;
        cx.spawn(async move |this, cx| {
            animate_height(native, height, cx).await;
            let _ = this.update(cx, |view, cx| {
                view.resizing = false;
                if closing {
                    view.player.update(cx, |p, cx| {
                        p.list_open = false;
                        p.search(None);
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    pub fn scroll_to_selection(&self, strategy: ScrollStrategy, cx: &App) {
        self.scroll.scroll_to_item(self.player.read(cx).selection, strategy);
    }

    fn update_player<R>(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Player) -> R) -> R {
        let result = self.player.update(cx, |player, cx| {
            let result = action(player);
            cx.notify();
            result
        });
        if self.player.read(cx).list_open {
            self.scroll_to_selection(ScrollStrategy::Nearest, cx);
        }
        result
    }

    /// Plays the selected row and hands the keys back.
    fn choose_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = self.update_player(cx, |p| p.choose(p.selection)) {
            self.show_notice(err, cx);
            return;
        }
        self.scroll_to_selection(ScrollStrategy::Center, cx);
        self.give_keys_back(window);
    }

    pub fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let key = &event.keystroke;
        let mods = &key.modifiers;
        if self.toggle_key.borrow().as_ref().is_some_and(|chord| chord.matches(key))
            || (mods.platform && !mods.control && key.key == "w")
        {
            return self.hide(window, cx);
        }
        if self.player.read(cx).query.is_some() {
            return self.on_search_key(event, window, cx);
        }
        if event.is_held && self.hold.as_ref().is_some_and(|hold| hold.key == key.key) {
            return;
        }
        // What the key types, with shift and the keyboard layout applied: `/` is shift+7 on a Turkish
        // keyboard, so characters are matched on this rather than on the key's name.
        let typed = if mods.control || mods.platform { None } else { key.key_char.as_deref() };
        let list_open = self.player.read(cx).list_open;

        if mods.control && !mods.platform && list_open {
            let half = (VISIBLE_ROWS / 2) as isize;
            match key.key.as_str() {
                "d" => self.update_player(cx, |p| p.move_selection(half)),
                "u" => self.update_player(cx, |p| p.move_selection(-half)),
                "n" => self.update_player(cx, |p| p.move_selection(1)),
                "p" => self.update_player(cx, |p| p.move_selection(-1)),
                _ => {}
            }
            return;
        }
        if mods.control || mods.platform {
            return;
        }

        if let Some(digit) = typed.and_then(|t| t.parse::<usize>().ok()).filter(|d| *d < 10)
            && (digit > 0 || self.count.is_some())
        {
            self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(digit).min(9999));
            self.pending_g = false;
            cx.notify();
            return;
        }
        let counted = self.count.is_some();
        let count = self.count.take().unwrap_or(1);
        let pending_g = std::mem::take(&mut self.pending_g);
        cx.notify();

        match (key.key.as_str(), typed) {
            ("escape", _) if counted || pending_g => {} // cancels the count, like vim
            ("escape", _) => self.give_keys_back(window),
            (_, Some("/")) => {
                self.set_list_open(true, window, cx);
                self.update_player(cx, |p| p.search(Some(String::new())));
            }
            (_, Some("o")) => self.toggle_list(window, cx),
            ("tab", _) if list_open => self.update_player(cx, Player::switch_tab),
            ("enter", _) if list_open => self.choose_selection(window, cx),
            (_, Some("g")) if list_open && pending_g => self.update_player(cx, |p| p.select(0)),
            (_, Some("g")) if list_open => self.pending_g = true,
            (_, Some("G")) if list_open => {
                self.update_player(cx, |p| p.select(if counted { count - 1 } else { usize::MAX }))
            }
            ("up", _) | (_, Some("k")) if list_open => self.update_player(cx, |p| p.move_selection(-(count as isize))),
            ("down", _) | (_, Some("j")) if list_open => self.update_player(cx, |p| p.move_selection(count as isize)),
            ("up", _) | (_, Some("=" | "+")) => self.update_player(cx, |p| p.change_volume(0.05)),
            ("down", _) | (_, Some("-")) => self.update_player(cx, |p| p.change_volume(-0.05)),
            ("space", _) => self.update_player(cx, Player::toggle_pause),
            ("right", _) | (_, Some("l")) => self.start_hold(key.key.clone(), true, count, window, cx),
            ("left", _) | (_, Some("h")) => self.start_hold(key.key.clone(), false, count, window, cx),
            _ => {}
        }
    }

    /// Starts a hold. If the key is still down after HOLD_DELAY, it seeks until the key comes up. A shorter
    /// press changes the song in `on_key_up`.
    fn start_hold(&mut self, key: String, forward: bool, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let step = if forward { SEEK_STEP } else { -SEEK_STEP };
        let seek = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            loop {
                let held = this
                    .update_in(cx, |view, window, cx| {
                        // The key-up goes to whatever has the keys, so without them the hold is over.
                        if !window.is_window_active() {
                            view.hold = None;
                        }
                        let Some(hold) = view.hold.as_mut() else { return false };
                        hold.seeking = true;
                        view.update_player(cx, |p| p.seek_by(step));
                        true
                    })
                    .unwrap_or(false);
                if !held {
                    break;
                }
                cx.background_executor().timer(SEEK_EVERY).await;
            }
        });
        self.hold = Some(Hold { key, forward, count, seeking: false, _seek: seek });
    }

    pub fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.hold.as_ref().is_some_and(|hold| hold.key == event.keystroke.key) {
            return;
        }
        let Some(hold) = self.hold.take() else { return };
        if hold.seeking {
            return;
        }
        let count = hold.count as isize;
        match (hold.forward, count) {
            (true, _) => self.update_player(cx, |p| p.advance(count)),
            (false, 1) => self.update_player(cx, Player::prev),
            (false, _) => self.update_player(cx, |p| p.advance(-count)),
        }
    }

    /// Keys while searching, as in fzf: typing narrows the list, up/down or ctrl+n/p move, enter plays,
    /// esc ends the search.
    fn on_search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        let mut query = self.player.read(cx).query.clone().unwrap_or_default();
        match key.key.as_str() {
            "escape" => return self.update_player(cx, |p| p.search(None)),
            "enter" => return self.choose_selection(window, cx),
            "up" => return self.update_player(cx, |p| p.move_selection(-1)),
            "down" => return self.update_player(cx, |p| p.move_selection(1)),
            // j and k are letters to search for here, so tab and shift+tab move instead.
            "tab" if mods.shift => return self.update_player(cx, |p| p.move_selection(-1)),
            "tab" => return self.update_player(cx, |p| p.move_selection(1)),
            "p" if mods.control => return self.update_player(cx, |p| p.move_selection(-1)),
            "n" if mods.control => return self.update_player(cx, |p| p.move_selection(1)),
            "u" if mods.control => query.clear(),
            "w" if mods.control => {
                let kept = query.trim_end().rfind(' ').map_or(0, |at| at + 1);
                query.truncate(kept);
            }
            "backspace" if query.is_empty() => return self.update_player(cx, |p| p.search(None)),
            "backspace" => {
                query.pop();
            }
            _ => match key.key_char.as_deref() {
                Some(text) if !mods.control && !mods.platform && !text.chars().any(char::is_control) => {
                    query.push_str(text)
                }
                _ => return,
            },
        }
        self.update_player(cx, |p| p.search(Some(query)));
    }

    /// Plays a dropped song or folder, or adds a dropped folder of playlists as a music folder.
    fn on_drop(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.player.read(cx).list_open;
        match self.update_player(cx, |p| p.take_drop(paths.paths())) {
            Ok(message) => {
                if message != "playing" {
                    self.show_notice(message, cx);
                    self.player.update(cx, |p, cx| {
                        p.library = None;
                        p.refresh_library(cx);
                    });
                }
                if !was_open && self.player.read(cx).list_open {
                    self.fit_to_list(window, cx, false);
                    self.scroll_to_selection(ScrollStrategy::Center, cx);
                }
            }
            Err(err) => self.show_notice(err, cx),
        }
    }

    pub fn button(&self, id: &'static str, icon: &'static str, size: f32, action: fn(&mut Player)) -> impl IntoElement {
        let player = self.player.clone();
        div()
            .id(id)
            .relative()
            .w(px(24.))
            .h(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                player.update(cx, |player, cx| {
                    action(player);
                    cx.notify();
                })
            })
            .child(svg().path(icon).size(px(size)).text_color(rgb(0xffffff)))
            .child(control_marker())
    }

    pub fn tab(&self, id: &'static str, label: &'static str, tab: Tab, active: Tab) -> impl IntoElement {
        let player = self.player.clone();
        div()
            .id(id)
            .relative()
            .cursor_pointer()
            .text_color(if tab == active { rgb(0xffffff) } else { rgba(0xebebf599) })
            .when(tab == active, |d| d.font_weight(FontWeight::SEMIBOLD))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                player.update(cx, |player, cx| {
                    player.set_tab(tab);
                    cx.notify();
                })
            })
            .child(label)
            .child(control_marker())
    }

    fn list_header(&self, has_keys: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.player.read(cx);
        let faint = rgba(0xebebf566);
        let header = div().flex().items_center().gap(px(14.)).h(px(26.)).px(px(8.)).text_size(px(11.));
        if let Some(query) = &p.query {
            let found = format!("{}/{}", p.rows.len(), p.items.len());
            return header
                .child(div().text_color(faint).child("/"))
                .child(div().flex_1().min_w_0().truncate().child(format!("{query}▏")))
                .child(div().text_color(faint).child(found));
        }
        let hint: SharedString = match (self.count, has_keys) {
            (Some(count), _) => count.to_string().into(),
            (None, true) => "/ search · j/k · enter · esc".into(),
            (None, false) => "/ search".into(),
        };
        header
            .child(self.tab("tab-songs", "Songs", Tab::Songs, p.tab))
            .child(self.tab("tab-playlists", "Playlists", Tab::Playlists, p.tab))
            .child(div().flex_1())
            .child(
                // Not a control: a click here gives the panel the keys and starts the search.
                div()
                    .id("search")
                    .cursor_pointer()
                    .text_color(faint)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_player(cx, |p| p.search(Some(String::new())));
                    }))
                    .child(hint),
            )
    }

    pub fn list(&self, has_keys: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.player.read(cx);
        let count = p.rows.len();
        let empty = match (p.tab, p.query.is_some()) {
            (_, true) => "No match",
            (Tab::Songs, _) if p.folder.is_none() => "Nothing playing yet: pick a playlist under Playlists",
            (Tab::Playlists, _) if p.library.is_none() => "Looking through the music folders…",
            (Tab::Playlists, _) => "No music folders yet",
            _ => "Nothing here",
        };
        let ask_for_folder = p.tab == Tab::Playlists && p.query.is_none() && p.library.is_some() && count == 0;
        let requests = self.requests.clone();
        div()
            .h(px(LIST_HEIGHT))
            .flex()
            .flex_col()
            .px(px(8.))
            .pb(px(8.))
            .text_size(px(12.))
            .child(self.list_header(has_keys, cx))
            .when(count == 0, |d| d.child(div().px(px(8.)).py(px(6.)).text_color(rgba(0xebebf599)).child(empty)))
            .when(ask_for_folder, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .child(
                            div()
                                .id("add-folder")
                                .relative()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(rgba(0xffffff26))
                                .hover(|s| s.bg(rgba(0xffffff3d)))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, _| {
                                    let _ = requests.unbounded_send(TrayAction::AddFolder);
                                })
                                .child("Choose a Music Folder…")
                                .child(control_marker()),
                        )
                        .child(div().text_color(rgba(0xebebf599)).child("or drop one here")),
                )
            })
            .when(count > 0, |d| {
                d.child(
                    uniform_list(
                        "rows",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                            let p = this.player.read(cx);
                            let current = p.current_row();
                            let accent = HighlightStyle {
                                color: Some(rgb(0xffd60a).into()),
                                font_weight: Some(FontWeight::BOLD),
                                ..Default::default()
                            };
                            range
                                .filter_map(|row| {
                                    let item = p.items.get(*p.rows.get(row)?)?;
                                    let highlights = p.highlights.get(row).cloned().unwrap_or_default();
                                    let name = StyledText::new(item.name.clone())
                                        .with_highlights(highlights.into_iter().map(|range| (range, accent)));
                                    let player = this.player.clone();
                                    let view = cx.entity();
                                    Some(
                                        div()
                                            .id(row)
                                            .relative()
                                            .w_full()
                                            .h(px(ROW_HEIGHT))
                                            .px(px(8.))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .rounded(px(5.))
                                            .cursor_pointer()
                                            .when(row == p.selection, |d| d.bg(rgba(0xffffff26)))
                                            .hover(|s| s.bg(rgba(0xffffff14)))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .on_click(move |_, _, cx| {
                                                let result = player.update(cx, |p, cx| {
                                                    p.select(row);
                                                    let result = p.choose(row);
                                                    cx.notify();
                                                    result
                                                });
                                                if let Err(err) = result {
                                                    view.update(cx, |view, cx| view.show_notice(err, cx));
                                                }
                                            })
                                            .child(div().w(px(10.)).child(if Some(row) == current {
                                                "♪"
                                            } else {
                                                ""
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .when(Some(row) == current, |d| d.font_weight(FontWeight::SEMIBOLD))
                                                    .child(name),
                                            )
                                            .child(div().text_color(rgba(0xebebf599)).child(item.detail.clone()))
                                            .child(control_marker()),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .flex_1(),
                )
            })
    }
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        clear_controls();
        let has_keys = window.is_window_active();
        let p = self.player.read(cx);
        let position = p.position();
        let duration = p.track.duration;
        let fraction =
            if duration.is_zero() { 0. } else { (position.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.) };
        let playlist: SharedString = if p.playlist.is_empty() { "Rexbox".into() } else { p.playlist.clone().into() };
        let counter = if p.stopped() { String::new() } else { format!("{} / {}", p.index + 1, p.order.len()) };
        let title = if p.stopped() { "Nothing playing".to_string() } else { p.track.title.clone() };
        let secondary = rgba(0xebebf599);
        let (artist, artist_color): (SharedString, _) = match &self.notice {
            Some(notice) => (notice.clone(), rgb(0xffd60a)),
            None if p.track.artist.is_empty() => (" ".into(), secondary),
            None => (p.track.artist.clone().into(), secondary),
        };
        let play_icon = if p.playing() { "icons/pause.svg" } else { "icons/play.svg" };
        let list_open = p.list_open;

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .on_drop(cx.listener(Self::on_drop))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(rgba(0x0a84ff33)))
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if has_keys { rgba(0xffffff40) } else { rgba(0x00000000) })
            .bg(rgba(0x1e1e2099))
            .font_family(".SystemUIFont")
            .text_color(rgb(0xffffff))
            .child(
                div()
                    .h(px(PANEL_HEIGHT))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(11.))
                            .text_color(secondary)
                            .child(div().flex_1().min_w_0().truncate().child(playlist))
                            .child(div().child(counter))
                            .child(
                                div()
                                    .id("list")
                                    .relative()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_list(window, cx)))
                                    .child(svg().path("icons/list.svg").size(px(12.)).text_color(if list_open {
                                        rgb(0xffffff)
                                    } else {
                                        secondary
                                    }))
                                    .child(control_marker()),
                            ),
                    )
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(title))
                    .child(div().text_size(px(12.)).text_color(artist_color).truncate().child(artist))
                    .child(
                        div()
                            .mt(px(6.))
                            .h(px(4.))
                            .w_full()
                            .rounded_full()
                            .bg(rgba(0xffffff2e))
                            .child(div().h_full().w(relative(fraction)).rounded_full().bg(rgba(0xffffffd9))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.))
                            .text_color(secondary)
                            .child(clock(position))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(18.))
                                    .child(self.button("prev", "icons/prev.svg", 13., Player::prev))
                                    .child(self.button("play", play_icon, 18., Player::toggle_pause))
                                    .child(self.button("next", "icons/next.svg", 13., Player::next)),
                            )
                            .child(clock(duration)),
                    ),
            )
            .when(list_open, |d| d.child(self.list(has_keys, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keystroke(key: &str, modifiers: Modifiers) -> Keystroke {
        Keystroke { modifiers, key: key.into(), key_char: None }
    }

    #[test]
    fn chords_match_their_key_and_only_their_modifiers() {
        let cmd = Modifiers { platform: true, ..Default::default() };
        let chord = Chord::parse("cmd+`").unwrap();
        assert!(chord.matches(&keystroke("`", cmd)));
        assert!(!chord.matches(&keystroke("`", Modifiers { shift: true, ..cmd })));
        assert!(!chord.matches(&keystroke("`", Modifiers::default())));

        let all = Modifiers { platform: true, control: true, shift: true, ..Default::default() };
        assert!(Chord::parse("shift+ctrl+cmd+m").unwrap().matches(&keystroke("m", all)));
        assert!(Chord::parse("cmd++").unwrap().matches(&keystroke("+", cmd)));
        assert!(Chord::parse("cmd+return").unwrap().matches(&keystroke("enter", cmd)));
    }

    #[test]
    fn chords_the_panel_cant_match_are_none() {
        assert_eq!(Chord::parse("ctrl+b>c"), None);
        assert_eq!(Chord::parse("cmd+[Backquote]"), None);
        assert_eq!(Chord::parse("hyper+m"), None);
        assert_eq!(Chord::parse(""), None);
    }
}
