//! Everything Feather remembers between runs: settings, bookmarks, history, downloads and the
//! last session. Files are plain JSON in the user's local app-data folder, written atomically
//! (temp file, then rename) so a crash never leaves a half-written file behind.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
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
    /// SafeSearch asked of the search engine with every search: "engine" (leave it to the
    /// engine's own setting), "off", "moderate" or "strict". See nav::search_url.
    pub safe_search: String,
    pub restore_session: bool,
    pub show_bookmarks_bar: bool,
    pub https_first: bool,
    pub tracking_prevention: String,
    pub smartscreen: bool,
    pub block_popups: bool,
    pub block_ads: bool,
    /// Sites where you allowed ads (see ads::site_key).
    pub ads_allowed: Vec<String>,
    pub suspend_background: bool,
    pub unload_after_min: u32,
    pub compress_on_minimize: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: "duckduckgo".into(),
            safe_search: "engine".into(),
            restore_session: true,
            show_bookmarks_bar: true,
            https_first: true,
            // Edge's own default. Strict also blocks the scripts behind "Sign in with Facebook"
            // and similar buttons, so those sign-ins silently do nothing.
            tracking_prevention: "balanced".into(),
            smartscreen: true,
            block_popups: true,
            block_ads: true,
            ads_allowed: Vec::new(),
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

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Download {
    /// Names the download for this run of Feather (see `next_download_id`).
    #[serde(skip)]
    pub id: u64,
    pub url: String,
    pub path: String,
    pub state: String, // "in_progress" | "done" | "failed" | "cancelled"
    pub started: u64,
    /// Bytes saved so far; the file's size once it is done. 0 in lists from before Feather 0.1.3.
    #[serde(default)]
    pub received: u64,
    /// The whole file's size, when the server said it.
    #[serde(skip)]
    pub total: Option<u64>,
    /// Bytes per second, smoothed; 0 until it is known.
    #[serde(skip)]
    pub speed: u64,
    /// Started in this run of Feather: these are the ones the toolbar shows.
    #[serde(skip)]
    pub recent: bool,
    #[serde(skip)]
    pub private: bool,
}

/// A new download's id, unique for this run of Feather.
pub fn next_download_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Download {
    pub fn active(&self) -> bool {
        self.state == "in_progress"
    }

    pub fn file_name(&self) -> String {
        Path::new(&self.path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// How much is done, 0 to 100, if the file's size is known.
    pub fn percent(&self) -> Option<f64> {
        let total = self.total.filter(|t| *t > 0)?;
        Some((self.received as f64 / total as f64 * 100.0).min(100.0))
    }

    /// The line under the file's name: "12 MB of 50 MB · 3.2 MB/s · 12 s left".
    pub fn status(&self) -> String {
        match self.state.as_str() {
            "done" if self.received > 0 => format!("Done · {}", size_text(self.received)),
            "done" => "Done".into(),
            "cancelled" => "Cancelled".into(),
            "failed" => "Failed or stopped".into(),
            _ if self.received == 0 => "Starting…".into(),
            _ => {
                let total = self.total.filter(|t| *t >= self.received);
                let mut s = size_text(self.received);
                if let Some(t) = total {
                    s += &format!(" of {}", size_text(t));
                }
                if self.speed > 0 {
                    s += &format!(" · {}/s", size_text(self.speed));
                    if let Some(t) = total {
                        s += &format!(" · {}", time_left((t - self.received).div_ceil(self.speed)));
                    }
                }
                s
            }
        }
    }

    fn extension(&self) -> String {
        Path::new(&self.path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
    }

    /// The sort of file it is, for its icon.
    fn kind(&self) -> &'static str {
        match self.extension().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "svg" | "heic" | "ico" | "tif" | "tiff" => "image",
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" => "video",
            "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus" | "wma" => "audio",
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "iso" | "img" => "archive",
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub" => "document",
            _ if crate::runs_code(Path::new(&self.path)) => "program",
            _ => "file",
        }
    }

    /// Finished, but the file isn't where it was saved any more.
    pub fn gone(&self) -> bool {
        self.state == "done" && !Path::new(&self.path).exists()
    }

    /// What the toolbar and the Downloads page show (never the full path).
    pub fn view(&self) -> serde_json::Value {
        let gone = self.gone();
        serde_json::json!({
            "id": self.id,
            "url": self.url,
            "file": self.file_name(),
            "state": self.state,
            "status": if gone { "Moved or deleted".into() } else { self.status() },
            "kind": self.kind(),
            "gone": gone,
            "started": self.started,
            "percent": self.percent(),
        })
    }
}

/// A size the way Windows shows it (1 KB = 1024 bytes).
fn size_text(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let (mut v, mut unit) = (bytes as f64 / 1024.0, 0);
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    while v >= 999.5 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit > 0 && v < 99.95 { format!("{v:.1} {}", UNITS[unit]) } else { format!("{v:.0} {}", UNITS[unit]) }
}

fn time_left(secs: u64) -> String {
    match secs {
        0..60 => format!("{} s left", secs.max(1)),
        60..3600 => format!("{} min left", secs.div_ceil(60)),
        3600..86400 => format!("{} h {} min left", secs / 3600, secs % 3600 / 60),
        _ => "more than a day left".into(),
    }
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
    /// Sites where you allowed ads from an incognito tab: for this run only, never saved to disk.
    pub ads_allowed_private: Vec<String>,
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
        let mut downloads: Vec<Download> = read_json(&dir.join("downloads.json")).unwrap_or_default();
        for d in &mut downloads {
            d.id = next_download_id();
            // Still running when Feather last closed, which ended it.
            if d.active() {
                d.state = "failed".into();
            }
        }
        Self {
            settings: read_json(&dir.join("settings.json")).unwrap_or_default(),
            bookmarks: read_json(&dir.join("bookmarks.json")).unwrap_or_default(),
            history: read_json(&dir.join("history.json")).unwrap_or_default(),
            downloads,
            http_allowed: HashSet::new(),
            ads_allowed_private: Vec::new(),
            history_dirty: false,
            dir,
        }
    }

    /// The sites where ads are allowed, saved ones and this run's.
    pub fn ads_allowed(&self) -> impl Iterator<Item = &String> {
        self.settings.ads_allowed.iter().chain(&self.ads_allowed_private)
    }

    /// Allows ads on a site, or blocks them again.
    pub fn allow_ads(&mut self, site: &str, allow: bool, private: bool) {
        self.settings.ads_allowed.retain(|s| s != site);
        self.ads_allowed_private.retain(|s| s != site);
        if allow && private {
            self.ads_allowed_private.push(site.into());
        } else if allow {
            self.settings.ads_allowed.push(site.into());
            self.settings.ads_allowed.sort();
        }
        self.save_settings();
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

    /// Notes a download that starts now; returns its id.
    pub fn add_download(&mut self, url: &str, path: &Path, private: bool) -> u64 {
        let id = next_download_id();
        self.downloads.insert(
            0,
            Download {
                id,
                url: clip_url(url),
                path: path.to_string_lossy().into_owned(),
                state: "in_progress".into(),
                started: now(),
                recent: true,
                private,
                ..Default::default()
            },
        );
        self.downloads.truncate(MAX_DOWNLOADS);
        self.save_downloads();
        id
    }

    pub fn download(&self, id: u64) -> Option<&Download> {
        self.downloads.iter().find(|d| d.id == id)
    }

    /// Whether a running download is already saving to this file.
    pub fn downloading_to(&self, path: &Path) -> bool {
        let path = path.to_string_lossy().to_lowercase();
        self.downloads.iter().any(|d| d.active() && d.path.to_lowercase() == path)
    }

    pub fn download_progress(&mut self, id: u64, received: u64, total: Option<u64>, speed: u64) {
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id && d.active()) {
            (d.received, d.total, d.speed) = (received, total, speed);
        }
    }

    /// Ends a running download: `state` is "done", "failed" or "cancelled".
    pub fn finish_download(&mut self, id: u64, state: &str, received: u64) -> Option<Download> {
        let d = self.downloads.iter_mut().find(|d| d.id == id && d.active())?;
        d.state = state.into();
        d.received = received;
        let out = d.clone();
        self.save_downloads();
        Some(out)
    }

    pub fn clear_downloads(&mut self) {
        self.downloads.retain(Download::active);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_download_is_gone_and_only_when_it_was_done() {
        let here = std::env::current_exe().unwrap();
        let mut d = Download { path: here.to_string_lossy().into_owned(), state: "done".into(), received: 2048, ..Default::default() };
        assert!(!d.gone());
        assert_eq!(d.view()["status"], "Done · 2 KB");
        d.path = here.with_file_name("no such file.PDF").to_string_lossy().into_owned();
        assert!(d.gone());
        let v = d.view();
        assert_eq!((v["status"].as_str(), v["kind"].as_str(), v["gone"].as_bool()), (Some("Moved or deleted"), Some("document"), Some(true)));
        // A running or cancelled download has no file yet, and that's fine.
        for state in ["in_progress", "cancelled", "failed"] {
            d.state = state.into();
            assert!(!d.gone(), "{state}");
        }
    }

    #[test]
    fn programs_look_like_programs() {
        let kind = |f: &str| Download { path: format!("C:\\Downloads\\{f}"), ..Default::default() }.kind();
        assert_eq!(kind("setup.EXE"), "program");
        assert_eq!(kind("photo.jpg.exe"), "program");
        assert_eq!(kind("photo.jpg"), "image");
        assert_eq!(kind("backup.tar.gz"), "archive");
        assert_eq!(kind("no extension"), "file");
    }
}
