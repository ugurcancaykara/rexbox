//! Playback: the audio output, the queue, the panel's list, and what Control Center shows.

use std::{
    fs::File,
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use souvlaki::{MediaControls, MediaMetadata, MediaPlayback, MediaPosition};

use crate::{client::*, library::*};

pub type Output = (rodio::MixerDeviceSink, String);

pub fn default_output_name() -> String {
    rodio::cpal::default_host()
        .default_output_device()
        .and_then(|device| device.description().ok())
        .map(|description| description.name().to_string())
        .unwrap_or_default()
}

/// Opens the system's default output. rodio asks for a 2048-frame buffer by default, which AirPods
/// refuse (they take 15 to 960), so the system picks the buffer size.
pub fn open_output() -> Option<Output> {
    let device = rodio::cpal::default_host().default_output_device()?;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_default();
    let output = rodio::DeviceSinkBuilder::from_device(device)
        .and_then(|builder| builder.with_buffer_size(rodio::cpal::BufferSize::Default).open_stream());
    match output {
        Ok(mut output) => {
            output.log_on_drop(false);
            Some((output, name))
        }
        Err(err) => {
            log(format_args!("can't open {name}: {err}"));
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Songs,
    Playlists,
}

/// A row of the panel's list: a song of the playing folder, or a playlist.
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub detail: String,
}

pub struct Player {
    pub folder: Option<PathBuf>,
    pub list_open: bool,
    pub tab: Tab,
    pub items: Vec<Item>,
    /// The rows the list shows, as indexes into `items`. While searching, only the matches, best first.
    pub rows: Vec<usize>,
    /// The matched letters of each row, for highlighting.
    pub highlights: Vec<Vec<Range<usize>>>,
    /// What's typed after `/`, while searching.
    pub query: Option<String>,
    /// The selected row, an index into `rows`.
    pub selection: usize,
    pub output: Option<rodio::MixerDeviceSink>,
    pub device: String,
    /// An output being opened on another thread.
    pub opening: Option<Receiver<Option<Output>>>,
    pub ticks: u32,
    pub sink: Option<rodio::Player>,
    pub controls: Option<MediaControls>,
    pub order: Vec<PathBuf>,
    pub index: usize,
    pub playlist: String,
    pub track: Track,
    pub volume: f32,
    /// The playlists in the music folders. None until the first walk finishes.
    pub library: Option<Vec<Playlist>>,
    pub looking: bool,
    /// A music folder just added. Its first playlist is selected once the walk finishes.
    pub focus_folder: Option<PathBuf>,
    /// When the default output last changed and when a pause last came from outside the panel. Together
    /// they tell a pause sent by headphones coming off.
    pub output_changed_at: Option<Instant>,
    pub paused_from_outside_at: Option<Instant>,
    /// Whether another app was recording from the microphone at the last look. None while nothing watches,
    /// so music started during a call doesn't pause.
    pub microphone_was_in_use: Option<bool>,
    /// Paused because another app started recording from the microphone. Pausing, playing or changing the
    /// song by hand clears it.
    pub paused_for_microphone: bool,
}

/// A pause this close to an output change counts as headphones coming off. AirPods Max send a pause when
/// taken off, as the output moves to the speakers.
const HEADPHONES_LEAVING: Duration = Duration::from_secs(4);

impl Player {
    pub fn new() -> Self {
        Self {
            folder: None,
            list_open: false,
            tab: Tab::Songs,
            items: vec![],
            rows: vec![],
            highlights: vec![],
            query: None,
            selection: 0,
            output: None,
            device: String::new(),
            opening: None,
            ticks: 0,
            sink: None,
            controls: None,
            order: vec![],
            index: 0,
            playlist: String::new(),
            track: Track::default(),
            volume: 0.8,
            library: None,
            looking: false,
            focus_folder: None,
            output_changed_at: None,
            paused_from_outside_at: None,
            microphone_was_in_use: None,
            paused_for_microphone: false,
        }
    }

    pub fn stopped(&self) -> bool {
        self.sink.is_none()
    }

    pub fn playing(&self) -> bool {
        self.sink.as_ref().is_some_and(|sink| !sink.is_paused())
    }

    pub fn position(&self) -> Duration {
        self.sink.as_ref().map(|sink| sink.get_pos()).unwrap_or_default()
    }

    /// Starts opening the default output on another thread, unless that's already happening.
    pub fn request_output(&mut self) {
        if self.opening.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(open_output());
        });
        self.opening = Some(rx);
    }

    /// Whether the output has opened or failed. Starts opening it if needed, and moves playback to an
    /// output that just opened.
    pub fn output_ready(&mut self) -> bool {
        if self.opening.is_none() && self.output.is_none() {
            self.request_output();
        }
        let Some(opening) = &self.opening else { return true };
        match opening.try_recv() {
            Err(TryRecvError::Empty) => false,
            Ok(opened) => {
                self.opening = None;
                if let Some(output) = opened {
                    self.use_output(output);
                }
                true
            }
            Err(TryRecvError::Disconnected) => {
                self.opening = None;
                true
            }
        }
    }

    /// Opens the output and waits for it. This blocks the main thread, so it's a fallback for playing
    /// before the output opened.
    pub fn wait_for_output(&mut self) {
        if self.output.is_some() && self.opening.is_none() {
            return;
        }
        self.request_output();
        if let Some(opening) = self.opening.take()
            && let Ok(Some(output)) = opening.recv()
        {
            self.use_output(output);
        }
    }

    /// Switches to a newly opened output and carries on from the same place in the song.
    pub fn use_output(&mut self, (output, name): Output) {
        log(format_args!("audio output opened: {name}"));
        self.output = Some(output);
        self.device = name;
        let Some(old) = self.sink.take() else { return };
        let (position, mut paused) = (old.get_pos(), old.is_paused());
        drop(old);
        if paused && self.paused_from_outside_at.is_some_and(|at| at.elapsed() < HEADPHONES_LEAVING) {
            log(format_args!("kept playing on {}: the pause came with the headphones leaving", self.device));
            paused = false;
        }
        let path = self.order[self.index].clone();
        match self.open(&path) {
            Some(sink) => {
                let _ = sink.try_seek(position);
                if paused {
                    sink.pause();
                }
                self.sink = Some(sink);
                self.publish();
            }
            None => self.start(),
        }
    }

    /// A pause from media keys, Control Center or headphones. Headphones send one when they come off, and
    /// the music should carry on from the speakers, so a pause right after the output changed is ignored.
    pub fn pause_from_outside(&mut self) {
        if self.output_changed_at.is_some_and(|at| at.elapsed() < HEADPHONES_LEAVING) {
            log("ignored a pause that came with the headphones leaving");
            return;
        }
        if self.playing() {
            self.paused_from_outside_at = Some(Instant::now());
        }
        self.pause();
    }

    pub fn play(&mut self, dir: &Path) -> Result<(), String> {
        self.play_songs(dir, songs(dir))
    }

    /// Plays `list`, the songs of `dir`, shuffled.
    pub fn play_songs(&mut self, dir: &Path, mut list: Vec<PathBuf>) -> Result<(), String> {
        if list.is_empty() {
            return Err(format!("no songs in {}", tilde(dir)));
        }
        self.wait_for_output();
        if self.output.is_none() {
            return Err("no audio output could be opened".into());
        }
        fastrand::shuffle(&mut list);
        self.order = list;
        self.index = 0;
        self.playlist = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.folder = Some(dir.to_path_buf());
        self.start();
        if self.stopped() { Err(format!("none of the songs in {} would play", tilde(dir))) } else { Ok(()) }
    }

    /// Plays a song's folder, starting with that song.
    pub fn play_song(&mut self, song: &Path) -> Result<(), String> {
        let dir = song.parent().ok_or("a song needs a folder")?;
        self.play(dir)?;
        if let Some(at) = self.order.iter().position(|p| p == song) {
            self.order.swap(0, at);
            self.start();
        }
        Ok(())
    }

    /// Plays the song at `index`, moving on past songs that won't decode.
    pub fn start(&mut self) {
        self.paused_for_microphone = false;
        for _ in 0..self.order.len() {
            self.sink = None;
            let path = self.order[self.index].clone();
            if let Some(sink) = self.open(&path) {
                self.sink = Some(sink);
                self.track = read_tags(&path);
                self.publish();
                return;
            }
            self.step(1);
        }
        self.stop();
    }

    pub fn open(&self, path: &Path) -> Option<rodio::Player> {
        let output = self.output.as_ref()?;
        let source = rodio::Decoder::try_from(File::open(path).ok()?).ok()?;
        let sink = rodio::Player::connect_new(output.mixer());
        sink.set_volume(self.volume);
        sink.append(source);
        Some(sink)
    }

    /// Moves `index`, reshuffling when the playlist wraps around.
    pub fn step(&mut self, by: isize) {
        let next = self.index as isize + by;
        let len = self.order.len() as isize;
        if next >= len {
            fastrand::shuffle(&mut self.order);
            self.index = 0;
        } else if next < 0 {
            self.index = (len + next % len).rem_euclid(len) as usize;
        } else {
            self.index = next as usize;
        }
    }

    pub fn advance(&mut self, by: isize) {
        if self.stopped() {
            return;
        }
        self.step(by);
        self.start();
    }

    pub fn next(&mut self) {
        self.advance(1);
    }

    pub fn prev(&mut self) {
        self.paused_for_microphone = false;
        let Some(sink) = &self.sink else { return };
        if sink.get_pos() > Duration::from_secs(3) && sink.try_seek(Duration::ZERO).is_ok() {
            self.publish();
        } else {
            self.advance(-1);
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.playing() { self.pause() } else { self.resume() }
    }

    pub fn pause(&mut self) {
        self.paused_for_microphone = false;
        if let Some(sink) = &self.sink {
            sink.pause();
            self.publish();
        }
    }

    pub fn resume(&mut self) {
        self.paused_for_microphone = false;
        if let Some(sink) = &self.sink {
            sink.play();
            self.publish();
        }
    }

    /// Pauses when the screen locks or the Mac sleeps. Playback doesn't resume by itself, so music doesn't
    /// start on its own when the laptop is unlocked.
    pub fn pause_for(&mut self, reason: &str) {
        self.paused_for_microphone = false;
        if self.playing() {
            log(format_args!("paused: {reason}"));
            self.pause();
        }
    }

    /// Whether to look at the microphone: while playing, and while paused for it.
    pub fn watches_microphone(&self) -> bool {
        self.playing() || self.paused_for_microphone
    }

    /// Pauses when another app starts recording from the microphone, for a call or a voice message, and
    /// plays again once no app records, unless the music was paused, played or changed by hand in between.
    /// `in_use` is None while nothing watches, or when macOS doesn't say.
    pub fn microphone(&mut self, in_use: Option<bool>) {
        let was = std::mem::replace(&mut self.microphone_was_in_use, in_use);
        match (was, in_use) {
            (Some(false), Some(true)) if self.playing() => {
                log("paused: another app is recording from the microphone");
                self.pause();
                self.paused_for_microphone = true;
            }
            (_, Some(false)) if self.paused_for_microphone => {
                log("playing again: no app is recording from the microphone");
                self.resume();
            }
            _ => {}
        }
    }

    /// Stops and closes the audio output, which would otherwise keep Bluetooth headphones in use.
    pub fn stop(&mut self) {
        self.paused_for_microphone = false;
        self.sink = None;
        self.output = None;
        self.device.clear();
        self.order.clear();
        self.index = 0;
        self.playlist.clear();
        self.track = Track::default();
        self.publish();
    }

    pub fn change_volume(&mut self, delta: f32) {
        self.volume = (self.volume + delta).clamp(0., 1.);
        if let Some(sink) = &self.sink {
            sink.set_volume(self.volume);
        }
    }

    /// Runs four times a second. Starts the next song when one ends, and once a second checks whether the
    /// default output changed, opening the new one on another thread.
    pub fn tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if self.opening.is_some() {
            self.output_ready();
        } else if self.ticks.is_multiple_of(4) && self.output.is_some() {
            let name = default_output_name();
            if name != self.device {
                // `device` changes once the new output opens, so a failed open is tried again next second.
                log(format_args!("default output changed to {name}"));
                self.output_changed_at = Some(Instant::now());
                self.request_output();
            }
        }
        if self.sink.as_ref().is_some_and(|sink| sink.empty()) {
            self.advance(1);
        }
    }

    pub fn status(&self) -> String {
        if self.stopped() {
            return "stopped".into();
        }
        let state = if self.playing() { "playing" } else { "paused" };
        let song = if self.track.artist.is_empty() {
            self.track.title.clone()
        } else {
            format!("{} - {}", self.track.artist, self.track.title)
        };
        format!("{state}\t{}\t{song}", self.playlist)
    }

    pub fn open_list(&mut self) {
        self.list_open = true;
        self.tab = if self.folder.is_some() { Tab::Songs } else { Tab::Playlists };
        self.load_items();
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.load_items();
    }

    pub fn switch_tab(&mut self) {
        self.set_tab(if self.tab == Tab::Songs { Tab::Playlists } else { Tab::Songs });
    }

    /// Fills the list for the tab, ends any search, and selects the song or playlist that's playing.
    pub fn load_items(&mut self) {
        self.items = match self.tab {
            Tab::Songs => match &self.folder {
                Some(folder) => songs(folder)
                    .into_iter()
                    .map(|path| Item { name: song_name(&path), path, detail: String::new() })
                    .collect(),
                None => vec![],
            },
            Tab::Playlists => {
                let mut items: Vec<Item> = self
                    .library
                    .iter()
                    .flatten()
                    .map(|p| Item { path: p.path.clone(), name: p.name.clone(), detail: p.songs.to_string() })
                    .collect();
                // A folder played from outside the music folders, by a drop for instance, is listed first.
                if let Some(folder) = &self.folder
                    && !items.iter().any(|item| &item.path == folder)
                {
                    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    items.insert(0, Item { path: folder.clone(), name, detail: songs(folder).len().to_string() });
                }
                items
            }
        };
        self.query = None;
        self.filter();
        self.selection = self.current_row().unwrap_or(0);
    }

    /// Walks the music folders again on a background thread. A big folder takes a while, and the first
    /// read of ~/Desktop or ~/Documents can wait on macOS's permission prompt.
    pub fn refresh_library(&mut self, cx: &mut gpui::Context<Self>) {
        if self.looking {
            return;
        }
        self.looking = true;
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { playlists(&Settings::load().folders) }).await;
            let _ = this.update(cx, |p, cx| {
                p.library = Some(found);
                p.looking = false;
                if p.tab == Tab::Playlists && p.query.is_none() {
                    let selected = p.rows.get(p.selection).map(|&i| p.items[i].path.clone());
                    p.load_items();
                    let row = match p.focus_folder.take() {
                        Some(folder) => p.rows.iter().position(|&i| p.items[i].path.starts_with(&folder)),
                        None => selected.and_then(|path| p.rows.iter().position(|&i| p.items[i].path == path)),
                    };
                    if let Some(row) = row {
                        p.selection = row;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The row of the song or playlist that's playing.
    pub fn current_row(&self) -> Option<usize> {
        let current = match self.tab {
            Tab::Songs if !self.stopped() => self.order.get(self.index)?,
            Tab::Songs => return None,
            Tab::Playlists => self.folder.as_ref()?,
        };
        self.rows.iter().position(|&i| &self.items[i].path == current)
    }

    /// Starts, changes or ends (`None`) the search.
    pub fn search(&mut self, query: Option<String>) {
        let ended = query.is_none() && self.query.is_some();
        let selected = self.rows.get(self.selection).copied();
        self.query = query;
        self.filter();
        self.selection = if ended {
            // Back to the whole list, still on the row that was picked out.
            selected.and_then(|item| self.rows.iter().position(|&i| i == item)).unwrap_or(0)
        } else {
            0
        };
    }

    fn filter(&mut self) {
        match self.query.as_deref().filter(|q| !q.trim().is_empty()) {
            None => {
                self.rows = (0..self.items.len()).collect();
                self.highlights = vec![vec![]; self.items.len()];
            }
            Some(query) => {
                let mut found: Vec<(i32, usize, Vec<Range<usize>>)> = self
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| fuzzy_match(query, &item.name).map(|(score, ranges)| (score, i, ranges)))
                    .collect();
                found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                self.rows = found.iter().map(|f| f.1).collect();
                self.highlights = found.into_iter().map(|f| f.2).collect();
            }
        }
    }

    pub fn move_selection(&mut self, by: isize) {
        if !self.rows.is_empty() {
            self.selection = (self.selection as isize + by).clamp(0, self.rows.len() as isize - 1) as usize;
        }
    }

    pub fn select(&mut self, row: usize) {
        self.selection = row.min(self.rows.len().saturating_sub(1));
    }

    /// Plays the song or playlist at row `row`.
    pub fn choose(&mut self, row: usize) -> Result<(), String> {
        let Some(path) = self.rows.get(row).map(|&i| self.items[i].path.clone()) else { return Ok(()) };
        self.search(None);
        match self.tab {
            Tab::Songs => {
                if self.stopped()
                    && let Some(folder) = self.folder.clone()
                {
                    self.play(&folder)?;
                }
                if let Some(at) = self.order.iter().position(|p| *p == path) {
                    self.index = at;
                    self.start();
                }
                self.selection = self.current_row().unwrap_or(row);
            }
            Tab::Playlists => {
                self.play(&path)?;
                self.set_tab(Tab::Songs);
            }
        }
        Ok(())
    }

    /// Handles a drop on the panel. A song plays its folder starting with that song, a folder of songs
    /// plays, and a folder of playlists becomes a music folder.
    pub fn take_drop(&mut self, paths: &[PathBuf]) -> Result<String, String> {
        let path = paths.first().ok_or("nothing dropped")?;
        if path.is_file() {
            self.play_song(path)?;
            return Ok("playing".into());
        }
        if !songs(path).is_empty() {
            self.play(path)?;
            return Ok("playing".into());
        }
        let added = Settings::add_folder(path)?;
        self.list_open = true;
        self.set_tab(Tab::Playlists);
        Ok(added)
    }

    /// Moves `seconds` forward or back in the song, staying inside it.
    pub fn seek_by(&mut self, seconds: f64) {
        let Some(sink) = &self.sink else { return };
        let mut target = (sink.get_pos().as_secs_f64() + seconds).max(0.);
        let duration = self.track.duration.as_secs_f64();
        if duration > 1. {
            target = target.min(duration - 1.);
        }
        if let Err(err) = sink.try_seek(Duration::from_secs_f64(target)) {
            log(format_args!("can't seek: {err}"));
        }
        self.publish_position();
    }

    fn playback(&self) -> MediaPlayback {
        let progress = Some(MediaPosition(self.position()));
        match self.sink.as_ref() {
            None => MediaPlayback::Stopped,
            Some(sink) if sink.is_paused() => MediaPlayback::Paused { progress },
            Some(_) => MediaPlayback::Playing { progress },
        }
    }

    /// Updates the position Control Center shows, without sending the song's details and cover again.
    fn publish_position(&mut self) {
        let playback = self.playback();
        if let Some(controls) = self.controls.as_mut() {
            let _ = controls.set_playback(playback);
        }
    }

    /// Tells the system what's playing, for Control Center's Now Playing and the media keys.
    pub fn publish(&mut self) {
        let playback = self.playback();
        let cover = self.track.cover.as_deref().map(file_url);
        let Some(controls) = self.controls.as_mut() else { return };
        if !matches!(playback, MediaPlayback::Stopped) {
            let _ = controls.set_metadata(MediaMetadata {
                title: Some(&self.track.title),
                artist: (!self.track.artist.is_empty()).then_some(self.track.artist.as_str()),
                album: Some(&self.playlist),
                duration: Some(self.track.duration),
                cover_url: cover.as_deref(),
            });
        }
        let _ = controls.set_playback(playback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player_with(names: &[&str]) -> Player {
        let mut player = Player::new();
        player.items =
            names.iter().map(|n| Item { path: PathBuf::from(n), name: n.to_string(), detail: String::new() }).collect();
        player.search(None);
        player
    }

    /// A player that plays without an audio device.
    fn playing() -> Player {
        let mut player = Player::new();
        player.sink = Some(rodio::Player::new().0);
        player
    }

    #[test]
    fn the_microphone_pauses_and_playing_comes_back() {
        let mut p = playing();
        p.microphone(Some(false));
        p.microphone(Some(true));
        assert!(!p.playing() && p.paused_for_microphone);
        p.microphone(Some(true));
        assert!(!p.playing());
        p.microphone(Some(false));
        assert!(p.playing() && !p.paused_for_microphone);
    }

    #[test]
    fn music_started_during_a_call_keeps_playing() {
        let mut p = playing();
        p.microphone(Some(true));
        assert!(p.playing());
        p.microphone(Some(false));
        p.microphone(Some(true));
        assert!(!p.playing(), "the next call pauses it");
    }

    #[test]
    fn a_pause_by_hand_or_a_lock_lasts_past_the_call() {
        for by_hand in [true, false] {
            let mut p = playing();
            p.microphone(Some(false));
            p.microphone(Some(true));
            if by_hand {
                p.pause()
            } else {
                p.pause_for("a test lock")
            }
            assert!(!p.watches_microphone());
            p.microphone(None);
            assert!(!p.playing());
        }
    }

    #[test]
    fn playing_by_hand_during_a_call_stays() {
        let mut p = playing();
        p.microphone(Some(false));
        p.microphone(Some(true));
        p.resume();
        p.microphone(Some(true));
        p.microphone(Some(false));
        assert!(p.playing() && !p.paused_for_microphone);
    }

    #[test]
    fn search_narrows_and_ending_it_keeps_the_pick() {
        let mut p = player_with(&["Alpha One", "Beta", "Gamma", "Alpha Two"]);
        p.search(Some("two".into()));
        assert_eq!(p.rows, vec![3]);
        assert_eq!(p.selection, 0);
        p.search(None);
        assert_eq!(p.rows.len(), 4);
        assert_eq!(p.selection, 3, "the row picked while searching stays selected");
    }

    #[test]
    fn counts_stop_at_the_ends() {
        let mut p = player_with(&["a", "b", "c"]);
        p.move_selection(10);
        assert_eq!(p.selection, 2);
        p.move_selection(-10);
        assert_eq!(p.selection, 0);
        p.select(usize::MAX);
        assert_eq!(p.selection, 2);
    }

    #[test]
    fn stepping_back_wraps() {
        let mut p = player_with(&[]);
        p.order = vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
        p.step(-1);
        assert_eq!(p.index, 2);
        p.step(-4);
        assert_eq!(p.index, 1);
    }
}
