//! Music folders and their playlists, song tags, and the fuzzy search the list uses.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use lofty::{picture::PictureType, prelude::*};
use serde::{Deserialize, Serialize};

use crate::client::*;

pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "flac", "wav", "aif", "aiff"];

/// Playlists are looked for this many levels down, enough for Artist/Album without walking a whole disk.
const MAX_DEPTH: usize = 3;

/// Bundles and libraries are folders on disk, but their contents aren't playlists.
const SKIPPED_EXTENSIONS: &[&str] = &["app", "bundle", "framework", "musiclibrary", "photoslibrary", "tvlibrary"];

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// Replaces a leading `~` with the home folder.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    }
}

/// Writes the home folder as `~`, for showing paths.
pub fn tilde(path: &Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// The music folders, saved in ~/Library/Application Support/rexbox/settings.json.
#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

impl Settings {
    fn path() -> PathBuf {
        home().join("Library/Application Support/rexbox/settings.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path();
        let dir = path.parent().expect("settings live in a folder");
        std::fs::create_dir_all(dir).map_err(|err| format!("can't create {}: {err}", dir.display()))?;
        let json = serde_json::to_vec_pretty(self).map_err(|err| err.to_string())?;
        // Write a new file and rename it over the old one, so a crash can't leave half a file.
        let temporary = path.with_extension("json.new");
        std::fs::write(&temporary, json).map_err(|err| format!("can't write {}: {err}", temporary.display()))?;
        std::fs::rename(&temporary, &path).map_err(|err| format!("can't write {}: {err}", path.display()))
    }

    /// Adds a music folder and returns a message to show.
    pub fn add_folder(folder: &Path) -> Result<String, String> {
        let folder = folder.canonicalize().map_err(|_| format!("{} doesn't exist", folder.display()))?;
        if !folder.is_dir() {
            return Err(format!("{} isn't a folder", folder.display()));
        }
        let mut settings = Self::load();
        if settings.folders.contains(&folder) {
            return Ok(format!("{} is already a music folder", tilde(&folder)));
        }
        let found = playlists(std::slice::from_ref(&folder)).len();
        if found == 0 {
            return Err(format!("no songs in {} or the folders in it", tilde(&folder)));
        }
        settings.folders.push(folder.clone());
        settings.save()?;
        let playlists = if found == 1 { "playlist" } else { "playlists" };
        Ok(format!("added {} ({found} {playlists})", tilde(&folder)))
    }

    pub fn remove_folder(folder: &Path) -> Result<String, String> {
        let folder = &folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let mut settings = Self::load();
        let before = settings.folders.len();
        settings.folders.retain(|f| f != folder);
        if settings.folders.len() == before {
            return Err(format!("{} isn't a music folder", folder.display()));
        }
        settings.save()?;
        Ok(format!("removed {}", tilde(folder)))
    }
}

fn is_song(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    !name.starts_with('.') && AUDIO_EXTENSIONS.contains(&ext.as_str())
}

/// The songs directly in `dir`, by name.
pub fn songs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut songs: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|p| is_song(p)).collect();
    songs.sort_by_key(|path| song_name(path).to_lowercase());
    songs
}

/// The file name without its extension, as shown in lists.
pub fn song_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub struct Playlist {
    pub path: PathBuf,
    /// The path inside its music folder, like "Artist/Album", or the music folder's own name when the
    /// songs are right in it.
    pub name: String,
    pub folder: PathBuf,
    pub songs: usize,
}

/// Every folder with songs in the music folders, the music folders included, down to `MAX_DEPTH` levels.
/// Music folders keep the order they were added in, and the playlists in each are sorted by name.
pub fn playlists(folders: &[PathBuf]) -> Vec<Playlist> {
    let mut found = Vec::new();
    for folder in folders {
        let start = found.len();
        walk(folder, folder, 0, &mut found);
        found[start..].sort_by_key(|p: &Playlist| p.name.to_lowercase());
    }
    // A folder added both on its own and inside another music folder shows up once.
    let mut seen = std::collections::HashSet::new();
    found.retain(|p| seen.insert(p.path.clone()));
    found
}

fn walk(folder: &Path, dir: &Path, depth: usize, found: &mut Vec<Playlist>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut count = 0;
    let mut subfolders = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !SKIPPED_EXTENSIONS.contains(&ext.as_str()) {
                subfolders.push(path);
            }
        } else if is_song(&path) {
            count += 1;
        }
    }
    if count > 0 {
        let name = match dir.strip_prefix(folder) {
            Ok(inside) if !inside.as_os_str().is_empty() => inside.display().to_string(),
            _ => dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        found.push(Playlist { path: dir.to_path_buf(), name, folder: folder.to_path_buf(), songs: count });
    }
    if depth < MAX_DEPTH {
        for sub in subfolders {
            walk(folder, &sub, depth + 1, found);
        }
    }
}

pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

#[derive(Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub duration: Duration,
    /// The song's cover picture, saved to a file for Control Center.
    pub cover: Option<PathBuf>,
}

/// Reads the title, artist, length and cover of a song; the file name stands in for a missing title.
pub fn read_tags(path: &Path) -> Track {
    let fallback = song_name(path);
    let Ok(file) = lofty::read_from_path(path) else {
        return Track { title: fallback, ..Default::default() };
    };
    let tag = file.primary_tag().or_else(|| file.first_tag());
    let title = tag.and_then(|t| t.title().map(|s| s.into_owned())).filter(|s| !s.is_empty());
    let artist = tag.and_then(|t| t.artist().map(|s| s.into_owned())).unwrap_or_default();
    let cover = tag.and_then(|tag| {
        let pictures = tag.pictures();
        let picture = pictures.iter().find(|p| p.pic_type() == PictureType::CoverFront).or(pictures.first())?;
        let ext = picture.mime_type().and_then(|m| m.ext()).unwrap_or("jpg");
        // One file, overwritten for each song.
        let file = socket_path().with_file_name(format!("cover.{ext}"));
        std::fs::write(&file, picture.data()).ok().map(|_| file)
    });
    Track { title: title.unwrap_or(fallback), artist, duration: file.properties().duration(), cover }
}

/// Matches `query` against `text` like fzf. Each word of the query has to appear in the text with its
/// letters in order, ignoring case. Returns a score, higher for letters next to each other, at the start of
/// words and in shorter texts, and the byte ranges of the matched letters for highlighting.
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<Range<usize>>)> {
    let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, fold(c))).collect();
    let mut score = -(chars.len() as i32) / 8;
    let mut ranges = Vec::new();
    for word in query.split_whitespace() {
        let word: Vec<char> = word.chars().map(fold).collect();
        let (word_score, positions) = best_alignment(&word, &chars)?;
        score += word_score;
        for at in positions {
            let (start, c) = chars[at];
            ranges.push(start..start + text[start..].chars().next().map_or(c.len_utf8(), char::len_utf8));
        }
    }
    ranges.sort_by_key(|r| r.start);
    Some((score, ranges))
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The best place for `word` in `text`. Tries each place the first letter appears and takes the rest of
/// the letters greedily from there.
fn best_alignment(word: &[char], text: &[(usize, char)]) -> Option<(i32, Vec<usize>)> {
    let first = *word.first()?;
    let mut best: Option<(i32, Vec<usize>)> = None;
    for start in (0..text.len()).filter(|&i| text[i].1 == first) {
        let mut positions = vec![start];
        let mut at = start + 1;
        for &c in &word[1..] {
            while at < text.len() && text[at].1 != c {
                at += 1;
            }
            if at == text.len() {
                break;
            }
            positions.push(at);
            at += 1;
        }
        if positions.len() < word.len() {
            break; // later starts can't fit the word either
        }
        let score = alignment_score(&positions, text);
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, positions));
        }
    }
    best
}

fn alignment_score(positions: &[usize], text: &[(usize, char)]) -> i32 {
    let mut score = 0;
    for (n, &at) in positions.iter().enumerate() {
        score += 16;
        let previous = at.checked_sub(1).map(|i| text[i].1);
        if previous.is_none_or(|p| !p.is_alphanumeric()) {
            score += 10; // the start of a word
        }
        if n > 0 {
            let gap = at - positions[n - 1] - 1;
            score += if gap == 0 { 12 } else { -(gap.min(10) as i32) };
        }
    }
    score
}

/// A percent-encoded `file://` URL. souvlaki hands the cover to `NSURL URLWithString:`, which returns nil
/// for a path with a space in it.
pub fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(byte as char);
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_in_order_match() {
        assert!(fuzzy_match("safr", "summer-afro").is_some());
        assert!(fuzzy_match("xyz", "summer-afro").is_none());
        // Every word has to match, in any order.
        assert!(fuzzy_match("afro summer", "summer-afro").is_some());
        assert!(fuzzy_match("afro jazz", "summer-afro").is_none());
    }

    #[test]
    fn case_and_turkish_letters_fold() {
        assert!(fuzzy_match("SOLAR", "solar").is_some());
        assert!(fuzzy_match("şarkı", "Şarkı Söyle").is_some());
    }

    #[test]
    fn closer_matches_score_higher() {
        let (together, _) = fuzzy_match("solar", "SOLAR").unwrap();
        let (spread, _) = fuzzy_match("solar", "So Long And Run").unwrap();
        assert!(together > spread);
        let (start, _) = fuzzy_match("me", "Me and You").unwrap();
        let (middle, _) = fuzzy_match("me", "Some Time").unwrap();
        assert!(start > middle);
    }

    #[test]
    fn ranges_cover_the_matched_letters() {
        let text = "Şarkı Söyle";
        let (_, ranges) = fuzzy_match("şs", text).unwrap();
        let matched: String = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(matched, "ŞS");
    }

    #[test]
    fn file_urls_are_escaped() {
        assert_eq!(file_url(Path::new("/a b/c.jpg")), "file:///a%20b/c.jpg");
    }
}
