//! Everything Feather remembers between runs: settings, bookmarks, history, downloads and the
//! last session. Files are plain JSON in the user's local app-data folder, written atomically
//! (temp file, then rename) so a crash never leaves a half-written file behind.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub type SharedStore = Arc<Mutex<Store>>;

const MAX_HISTORY: usize = 5000;
const MAX_DOWNLOADS: usize = 200;
/// Longer addresses are not remembered (history, saved tabs), so a page can't fill the disk
/// or slow Feather down by visiting huge made-up URLs.
pub const MAX_URL: usize = 4096;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub search_engine: String,
    pub restore_session: bool,
    pub show_bookmarks_bar: bool,
    pub https_first: bool,
    pub tracking_prevention: String,
    pub smartscreen: bool,
    pub block_popups: bool,
    pub suspend_background: bool,
    pub unload_after_min: u32,
    pub compress_on_minimize: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: "duckduckgo".into(),
            restore_session: true,
            show_bookmarks_bar: true,
            https_first: true,
            tracking_prevention: "strict".into(),
            smartscreen: true,
            block_popups: true,
            suspend_background: true,
            unload_after_min: 10,
            compress_on_minimize: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    pub added: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited: u64,
    pub count: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Download {
    pub url: String,
    pub path: String,
    pub state: String, // "in_progress" | "done" | "failed"
    pub started: u64,
    #[serde(skip)]
    pub private: bool,
}

/// The tabs open when Feather last ran: the first window's, then the other windows'.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_windows: Vec<SessionWindow>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SessionWindow {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionTab {
    pub url: String,
    pub title: String,
}

pub struct Store {
    dir: PathBuf,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub downloads: Vec<Download>,
    /// Hosts the user chose to visit over plain HTTP this run. Never saved to disk.
    pub http_allowed: HashSet<String>,
    history_dirty: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Store {
    pub fn data_dir() -> PathBuf {
        // Debug builds keep a profile of their own, so testing never touches the Feather you use.
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("FEATHER_DATA_DIR") {
            return PathBuf::from(dir);
        }
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join(if cfg!(debug_assertions) { "Feather Dev" } else { "Feather" })
    }

    pub fn load() -> Self {
        let dir = Self::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        Self {
            settings: read_json(&dir.join("settings.json")).unwrap_or_default(),
            bookmarks: read_json(&dir.join("bookmarks.json")).unwrap_or_default(),
            history: read_json(&dir.join("history.json")).unwrap_or_default(),
            downloads: read_json(&dir.join("downloads.json")).unwrap_or_default(),
            http_allowed: HashSet::new(),
            history_dirty: false,
            dir,
        }
    }

    pub fn save_settings(&self) {
        write_json(&self.dir.join("settings.json"), &self.settings);
    }

    pub fn save_bookmarks(&self) {
        write_json(&self.dir.join("bookmarks.json"), &self.bookmarks);
    }

    pub fn save_downloads(&self) {
        let keep: Vec<&Download> = self.downloads.iter().filter(|d| !d.private).collect();
        write_json(&self.dir.join("downloads.json"), &keep);
    }

    /// History changes often, so it is saved on a timer and at exit instead of on every visit.
    pub fn flush_history(&mut self) {
        if self.history_dirty {
            write_json(&self.dir.join("history.json"), &self.history);
            self.history_dirty = false;
        }
    }

    pub fn load_session(&self) -> Option<Session> {
        read_json(&self.dir.join("session.json"))
    }

    pub fn save_session(&self, session: &Session) {
        write_json(&self.dir.join("session.json"), session);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Adds the page if it is not bookmarked, removes it if it is. Returns the new state.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str) -> bool {
        if let Some(i) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(i);
            self.save_bookmarks();
            false
        } else {
            let title = if title.trim().is_empty() { url } else { title };
            self.bookmarks.push(Bookmark {
                title: clip(title, 300),
                url: url.to_string(),
                added: now(),
            });
            self.save_bookmarks();
            true
        }
    }

    pub fn remove_bookmark(&mut self, url: &str) {
        self.bookmarks.retain(|b| b.url != url);
        self.save_bookmarks();
    }

    pub fn record_visit(&mut self, url: &str, title: &str) {
        if url.len() > MAX_URL {
            return;
        }
        if let Some(i) = self.history.iter().position(|h| h.url == url) {
            let mut e = self.history.remove(i);
            e.visited = now();
            e.count = e.count.saturating_add(1);
            if !title.is_empty() {
                e.title = clip(title, 300);
            }
            self.history.insert(0, e);
        } else {
            self.history.insert(
                0,
                HistoryEntry { url: url.to_string(), title: clip(title, 300), visited: now(), count: 1 },
            );
            self.history.truncate(MAX_HISTORY);
        }
        self.history_dirty = true;
    }

    pub fn update_title(&mut self, url: &str, title: &str) {
        if let Some(e) = self.history.iter_mut().find(|h| h.url == url) {
            e.title = clip(title, 300);
            self.history_dirty = true;
        }
    }

    pub fn remove_history(&mut self, url: &str) {
        self.history.retain(|h| h.url != url);
        self.history_dirty = true;
        self.flush_history();
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_dirty = true;
        self.flush_history();
    }

    pub fn add_download(&mut self, url: &str, path: &Path, private: bool) {
        self.downloads.insert(
            0,
            Download {
                url: clip_url(url),
                path: path.to_string_lossy().into_owned(),
                state: "in_progress".into(),
                started: now(),
                private,
            },
        );
        self.downloads.truncate(MAX_DOWNLOADS);
        self.save_downloads();
    }

    pub fn finish_download(&mut self, url: &str, path: Option<&Path>, ok: bool) -> Option<Download> {
        let url = clip_url(url);
        let d = self
            .downloads
            .iter_mut()
            .find(|d| d.url == url && d.state == "in_progress")?;
        d.state = if ok { "done".into() } else { "failed".into() };
        if let Some(p) = path {
            d.path = p.to_string_lossy().into_owned();
        }
        let out = d.clone();
        self.save_downloads();
        Some(out)
    }

    pub fn clear_downloads(&mut self) {
        self.downloads.retain(|d| d.state == "in_progress");
        self.save_downloads();
    }

    /// Address-bar suggestions: bookmarks first, then history by visits and recency.
    pub fn suggest(&self, text: &str, limit: usize) -> Vec<(String, String, &'static str)> {
        let q = text.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(String, String, &'static str)> = Vec::new();
        let hit = |title: &str, url: &str| {
            title.to_lowercase().contains(&q) || strip_scheme(url).to_lowercase().contains(&q)
        };
        for b in &self.bookmarks {
            if out.len() >= limit {
                break;
            }
            if hit(&b.title, &b.url) {
                out.push((b.title.clone(), b.url.clone(), "bookmark"));
            }
        }
        let mut hist: Vec<&HistoryEntry> = self
            .history
            .iter()
            .filter(|h| hit(&h.title, &h.url) && !out.iter().any(|o| o.1 == h.url))
            .take(200)
            .collect();
        // Prefer pages whose address starts with what was typed, then frequent ones.
        hist.sort_by_key(|h| {
            let starts = strip_scheme(&h.url).to_lowercase().trim_start_matches("www.").starts_with(&q);
            (!starts, std::cmp::Reverse(h.count))
        });
        for h in hist {
            if out.len() >= limit {
                break;
            }
            out.push((h.title.clone(), h.url.clone(), "history"));
        }
        out
    }

    /// Most visited sites for the new tab page.
    pub fn top_sites(&self, limit: usize) -> Vec<&HistoryEntry> {
        let mut v: Vec<&HistoryEntry> = self.history.iter().take(500).collect();
        v.sort_by_key(|h| std::cmp::Reverse(h.count));
        let mut seen = HashSet::new();
        v.into_iter()
            .filter(|h| seen.insert(crate::nav::host_of(&h.url).unwrap_or_default()))
            .take(limit)
            .collect()
    }
}

fn strip_scheme(url: &str) -> &str {
    url.split_once("://").map(|(_, r)| r).unwrap_or(url)
}

pub fn clip(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A download's address, cut to MAX_URL (data: and blob: downloads can be huge).
fn clip_url(url: &str) -> String {
    let mut end = url.len().min(MAX_URL);
    while !url.is_char_boundary(end) {
        end -= 1;
    }
    url[..end].to_string()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(_) => {
            // Keep the damaged file instead of overwriting it with defaults on the next save.
            let _ = std::fs::copy(path, path.with_extension("json.damaged"));
            None
        }
    }
}

/// Writes the whole file to a temp file, flushes it to the disk, then swaps it in, so a crash
/// or power cut leaves either the old file or the new one, never half of one.
fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) {
    use std::io::Write;
    let Ok(text) = serde_json::to_string(value) else { return };
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if written.is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
