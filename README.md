# Feather

A very light web browser for Windows, written in Rust.

Feather is a small Rust program (the window, tabs, toolbar, settings and safety rules) on top of
**Microsoft Edge WebView2**, the Chromium engine that ships with Windows 11 and is kept up to date
by Microsoft. Websites get the same engine as Chrome: modern JavaScript, video and audio,
WebGL/WebGPU, PDF viewing, DevTools and so on. Feather itself is a single small `.exe`.

## Install

Run **FeatherSetup.exe** (1.6 MB) and click **Install**. Feather installs for you only, so it
needs no admin rights. Setup:

- copies Feather to `%LOCALAPPDATA%\Programs\Feather` (about 1.6 MB on disk);
- adds Feather to the Start menu, and to your desktop if you leave that switch on;
- registers Feather with Windows as a browser, so you can choose it in **Settings > Apps >
  Default apps** (the finished screen has a button that opens Feather's page there). Windows
  never lets an app make itself the default: you choose it. Feather is also offered under
  "Open with" for web pages, PDFs and SVG/WebP images, and Win+R `feather` starts it;
- lists Feather in **Settings > Apps > Installed apps**, with Uninstall.

Setup checks that it arrived whole before installing anything. If Feather is open, Setup asks it
to quit first, so the tabs of all its windows are saved.

**Updating**: run a newer FeatherSetup.exe. It replaces Feather and keeps your bookmarks,
history, settings and tabs.

**Uninstalling**: use Settings > Apps > Installed apps > Feather > Uninstall. Your browsing
data is kept unless you switch on **Also delete browsing data**. Then it goes to the Recycle
Bin, so you can still restore it. Nothing else is left behind: the program folder, shortcuts and
Windows registrations are all removed.

For scripted installs: `FeatherSetup.exe --silent` (add `--desktop` for the desktop shortcut),
and `%LOCALAPPDATA%\Programs\Feather\uninstall.exe --uninstall --silent` (add `--delete-data`
to remove browsing data too).

FeatherSetup.exe isn't signed with a code-signing certificate. When it was downloaded from the
internet, SmartScreen may show "Windows protected your PC" the first time: click **More info**,
check the details, then **Run anyway**.

You can also skip Setup and run `feather.exe` directly from any folder of its own.

## Features

- Tabs: new, close, reopen closed tab, switch with the keyboard, middle-click to close,
  audio indicator with mute button, right-click menu (move to new window, mute, close others)
- Drag tabs: drag one along the tab bar to reorder it, pull it out of the bar to open it in a
  window of its own, or drop it on another window's toolbar to move it there. Esc while
  dragging puts it back. The page keeps running as it moves (nothing reloads), so a call, a chat
  or a video carries on.
- Several windows (Ctrl+N), each with its own tabs; **Merge all windows** in the menu brings
  them back together
- Address bar: type a web address or a search; suggestions from history and bookmarks
- Search engine of your choice: DuckDuckGo (default), Google, Bing, Brave or Startpage
- SafeSearch setting (Off, Moderate or Strict), sent along with every search you type in the
  address bar, so it also holds in incognito tabs and after you clear cookies. DuckDuckGo, Brave
  and Startpage follow it. Google and Bing can overrule it: Google keeps SafeSearch locked where
  local law requires it, and Bing until you confirm your age with Bing. Left at "Search engine's
  setting", nothing is added and the engine's own setting applies.
- New tab page with your most visited sites
- Bookmarks (star button, Ctrl+D) with a bookmarks bar and a bookmarks page
- History page with search, per-day groups and delete
- Downloads saved to your Downloads folder, shown as they happen: a downloads button joins the
  toolbar with the first download. Its ring fills up as files download (and turns while a file's
  size is unknown); a blue dot (done) or red dot (failed) waits there until you look. Click it for
  each file's progress, size, speed and time left. **Click a finished file to open it** with the
  app Windows uses for it; the button beside it shows it in its folder, cancels it, or downloads it
  again if it failed or is gone. The Downloads page (Ctrl+J) shows the same, live.
- A download carries on when you close its tab, and one the server breaks off is retried by the
  engine (up to five times) before it is marked as failed. Two downloads of the same address get
  two files.
- Ad blocker, on by default: ads, video ads (YouTube too) and pop-up ads, in incognito tabs as
  well. See *Ad blocker* below.
- Incognito tabs: nothing is written to disk
- Sign-in windows work as in Chrome: "Sign in with Google", "Continue with Facebook", Apple,
  payment and other pop-ups open as a tab linked to the page that opened them. When you're done
  the pop-up closes itself, the page gets the result and you're back on it.
- Restores your tabs from last time, in all your windows
- One Feather at a time: a link or file opened from another app opens as a new tab in the
  Feather that's already running, and brings it to the front
- Zoom, find in page, print, full screen, DevTools
- Settings page, About page with all shortcuts

## Look

Feather has a minimal, macOS-style look in Apple's system colors, light or dark to match Windows
(incognito windows are graphite).

- **No Windows title bar.** The toolbar is the top of the window, with red, yellow and green
  buttons on the left (close, minimize, maximize). They turn grey while another app is in front.
  Drag the toolbar to move the window, double-click it to maximize, right-click it for the window
  menu, and resize from any edge, including the top. Windows' Snap layouts pop-up (shown when you hover a Windows maximize button)
  isn't available, because there is no Windows maximize button.
- **Address bar** shows just the site's name while you browse, and the full address when you click
  into it. Reload, bookmark and mute sit inside it, and a thin bar along its bottom shows loading.
- **The tab bar appears once you have two tabs**, and the bookmarks bar once you have a bookmark.
- The Home button is gone; Alt+Home still goes to the new tab page.

The **logo** is a feather drawn from two arcs with one split. Its shaft and split form a quiet
"F". It is the app icon (taskbar, Alt+Tab, Explorer) and appears on the new tab page and the
memory chip. Source files are in `logo/`: the symbol as SVG, a simpler cut for 16–32 px, the app
icon tile, and `feather.ico`.

## Memory saving

- All tabs share **one** engine instead of a separate browser per window.
- A tab you leave drops to the engine's low memory target at once, is put to sleep after
  20 seconds (its scripts and timers stop) and is unloaded completely after 10 minutes (you can
  change this). It reloads when you click it. Tabs playing sound are left alone and keep their
  full memory, so music and video never stutter, and a YouTube playlist goes on to the next
  video: a tab counts as playing for a minute after its sound stops, and Feather asks the page
  whether a video or song is still playing (between two videos, during an ad or buffering).
- Tabs that keep a **live connection** stay awake too, so chat and calls don't get disconnected:
  Discord, Slack, WhatsApp Web, a video call. Before a tab sleeps, Feather asks the page whether it
  has an open WebSocket, a server-sent event stream or a WebRTC call in progress. (Connections a
  page opens inside a web worker aren't seen.) They still run at the low memory target.
- A tab that is **downloading a file** stays awake until the file is done.
- **Sign-ins don't get stuck** either: a page that opened a sign-in pop-up stays awake while the
  pop-up is open (up to 15 minutes), so it can take the result as soon as you finish. A tab you
  typed into in the last 5 minutes also stays awake, so a sign-in waiting for the code or link
  from your email or phone carries on while you look for it.
- Those background tabs keep their timers on time: Chromium's "intensive" throttling, which
  lets a hidden page's timers run only once a minute, is off. Measured in Feather 0.1.1, it
  stretched a page's 10-second heartbeat to 60 seconds after about a minute in the background,
  long enough for a chat server to drop the connection. Idle tabs are frozen outright instead.
- Tabs restored from last time stay unloaded until you click them.
- When all of Feather's windows are minimized, it moves its memory into Windows' compressed
  memory (not while something is playing).
- The engine runs with lean switches: no spare pre-started process, no back/forward page cache,
  one process per site, no translation or casting services. (JavaScript keeps its normal memory
  settings on purpose: see *Heavy sites*.)
- The ad blocker and tracking prevention keep ads and trackers from loading, which also saves
  memory.
- The leaf chip in the toolbar shows how much memory Feather is using right now.

Measured on a Windows 11 PC: with one site open (rust-lang.org) the leaf chip shows about
120–135 MB. Minimized for a few seconds, the whole engine drops to about 40 MB of RAM, and it
comes back as soon as you open the window again. `feather.exe` itself is under 1 MB.

## Heavy sites: video, 3D and web apps

Feather saves memory where it costs no smoothness, and leaves the engine at full speed for the
page you are using.

- **JavaScript at full speed.** An earlier Feather tuned V8 (Chrome's JavaScript engine) for
  size. That makes busy sites such as YouTube and web apps garbage-collect constantly. Measured
  in Feather: an allocation-heavy script (a 20,000-item feed rebuilt 200 times) took
  **147 ms** with normal settings against **1,216 ms** tuned for size. The cost is about 20–45 MB
  more on a YouTube page.
- **Smooth video on YouTube.** If your graphics chip can't decode AV1 (or VP9), Feather has
  YouTube send a format the chip can decode, instead of decoding AV1 on the CPU. Measured at
  1080p60 with the GPU's AV1 decoder switched off: **19%** of one CPU core with hardware VP9,
  against 49–56% for AV1 decoded in software, with no dropped frames either way. Nothing changes
  on PCs that decode AV1 in hardware. It also works for YouTube videos embedded in other sites.
- **3D and graphics** (WebGL, WebGPU, canvas, CSS effects) run on the graphics chip that drives
  your main screen, and Feather never throttles the page you are looking at. Measured: a heavy
  WebGL page ran at 164 fps on a 165 Hz screen, with 2 slow frames out of 823.
- **Hidden tabs stop using the CPU and graphics chip** (they sleep after 20 seconds), so they don't
  steal time from the page you are using.

Measured on a Windows 11 PC (RTX 3080): YouTube playing a 4K60 video in a normal window used about
880 MB in total across Feather's 10 processes (working set), with no dropped frames.

On a laptop with two graphics chips, Windows usually runs browsers on the power-saving one.
Feather leaves that choice to Windows, so it doesn't drain the battery on every page.

## Ad blocker

It is built into Feather, so there is no extension to install.

- **Ads never load.** Requests to about 250 ad networks don't leave your computer. Feather answers
  them itself, the way the network would when it has no ad to show.
- **Sites get little to notice.** The usual checks for ad blockers look for failed requests, missing
  ad scripts or hidden ad boxes. Ad scripts report that they loaded, requests succeed, and the
  "bait" boxes sites plant to catch a blocker are left alone.
- **Pop-up ads** hung on your clicks don't open: windows from pop-up networks, and windows that open
  when you click an empty spot, a video player or one of the site's own links. A note offers
  **Open** in case it was a window you wanted. Sign-in, sharing and payment windows are left alone.
- **Sites' own ads** are hidden on Google, Bing, DuckDuckGo and Reddit, and taken out of YouTube
  videos.
- **If a site doesn't work**, open the ⋯ menu and turn off **Block ads on this site**. Settings lists
  the sites where you did, and has a switch for the whole blocker.

What it can't do: no blocker is invisible to every site, and some, YouTube above all, keep changing
how they look for one. Ads that a site serves from its own address, such as those in Facebook, X or
Twitch, still show, and so can a pop-up from a real button to a network that isn't on the list. The
list (`src/ads/networks.txt`) is written for Feather and much shorter than the ones big ad blockers
use.

## Safety

- **Chromium sandbox**: every site runs in a locked-down process, and the engine gets Microsoft's
  security updates automatically through Windows Update.
- **An honest address bar**: it shows the page you are actually looking at. While a new page
  loads, the old address stays until the new page arrives, so a page can't put a bank's address
  over its own content.
- **HTTPS first**: `http://` addresses are upgraded to `https://`. If the secure version fails, or
  the site sends you back to `http://`, Feather shows a warning page first and you decide whether
  to continue. A broken security certificate is named as such.
- **Tracking prevention** and **Microsoft Defender SmartScreen** (phishing and malware
  warnings) are on by default. Tracking prevention is set to Balanced, Edge's own default. Strict
  (in Settings) blocks more, but it also blocks the scripts behind sign-in buttons such as
  "Continue with Facebook", which then do nothing.
- **Websites can't reach the browser**: pages (and frames inside pages) can't open Feather's own
  pages, can't send it commands, can't open files on your computer, and can't launch apps
  (links such as `ms-settings:`, `search-ms:` or other app protocols are blocked). Nor can they
  mark parts of themselves as a title bar that drags Feather's window (the engine's support for
  the CSS `app-region` is off).
- **Mail and phone links** (`mailto:`, `tel:`) only work when you click them, and Feather asks
  first, showing which site asks and the full link. The link is passed on in a safe form, so it
  can't slip extra instructions to your mail app.
- **Local files**: a file you open yourself may link to other files on your PC, never to
  network shares.
- **Pop-ups** need a click and open as tabs. Links that open a new tab are cut off from the page
  that opened them (as in Chrome); a pop-up window the page opened itself, such as a sign-in
  window, stays linked to it so it can send the result back. Pop-ups can't open Feather's own
  pages, files on your computer or apps.
- **Full screen**: when a page goes full screen, Feather shows "*site* is now full screen. Press
  Esc to exit." so a page can't pretend to be your desktop or another app.
- **No password saving** and no form autofill in the browser.
- **Downloads** go only to your Downloads folder, with cleaned-up file names, and open only when
  you click them. Programs, scripts, shortcuts and disk images (`.exe`, `.msi`, `.bat`, `.ps1`,
  `.js`, `.lnk`, `.iso` and similar) are only saved after you say yes. Files stay marked as coming
  from the web, so Windows makes its own checks when you open one. "Show in folder" asks Windows
  to highlight the file and never starts a program by name.
- Feather's own pages use a strict Content Security Policy, can't be framed, and show all
  website text as plain text.
- Your saved data is written safely: a crash or power cut can't leave a half-written file, a
  damaged file is kept aside instead of being overwritten, and very long addresses are not stored.
- **Clear browsing data** (Ctrl+Shift+Delete) removes history, the download list, cookies, cache
  and site data. Bookmarks and settings are kept.

## Keyboard shortcuts

| Action | Keys |
| --- | --- |
| New tab / incognito tab | Ctrl+T / Ctrl+Shift+N |
| New window / close window | Ctrl+N / Ctrl+Shift+W |
| Close tab / reopen closed tab | Ctrl+W / Ctrl+Shift+T |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Go to tab 1–8 / last tab | Ctrl+1…8 / Ctrl+9 |
| Address bar | Ctrl+L, Alt+D, F6 |
| Back / forward | Alt+Left / Alt+Right |
| Reload | F5, Ctrl+R |
| Find in page | Ctrl+F |
| Zoom in / out / reset | Ctrl+Plus / Ctrl+Minus / Ctrl+0 |
| Print | Ctrl+P |
| Bookmark page / bookmarks bar | Ctrl+D / Ctrl+Shift+B |
| New tab page in this tab | Alt+Home |
| History / downloads / bookmarks | Ctrl+H / Ctrl+J / Ctrl+Shift+O |
| Full screen | F11 |
| Developer tools | F12, Ctrl+Shift+I |
| Clear browsing data | Ctrl+Shift+Delete |

## What Feather does not have

Feather gets Chrome's web engine, not Chrome's whole product. It does **not** have Chrome Web
Store extensions, Google account sync, a built-in password manager (on purpose), Google
Translate, or casting. Its memory use starts at roughly 100 MB, because the Chromium engine
itself always runs a few helper processes (browser, GPU, network, storage). Each open site adds
its own process on top.

If you don't use Setup, keep `feather.exe` in its own folder (not in Downloads), like any
program: Windows looks for some system files next to the program first.

## Requirements

- Windows 10 or 11 (64-bit)
- Microsoft Edge WebView2 Runtime: already installed on Windows 11 and on most Windows 10 PCs.
  If it's missing, Feather says so on start, and Setup offers to open Microsoft's download page.

## Your data

Settings, bookmarks, history, the download list and your open tabs are saved as JSON files in
`%LOCALAPPDATA%\Feather`. The engine's cookies and cache live in the `engine` folder inside it.
Delete `%LOCALAPPDATA%\Feather` (with Feather closed) to reset Feather completely.

Setup's own window uses a small throwaway folder, `Feather Setup`, in your Temp folder. Windows'
disk cleanup removes it like any other temporary file.

## Building from source

1. Install Rust from <https://rustup.rs> and the Visual Studio C++ Build Tools.
2. In this folder, run:

   ```powershell
   cargo build --release
   ```

   The browser is then `target\release\feather.exe`. It is a normal Windows app: no console
   window opens with it.

3. To build the installer as well, run:

   ```powershell
   .\make-installer.ps1
   ```

   It builds both programs and packs `feather.exe` into `FeatherSetup.exe` in this folder,
   with a checksum Setup verifies before it installs. It also keeps your user name and folder
   names out of the programs (Rust records source paths for internal error messages), so the
   files are safe to share.

The app icon is embedded by `build.rs` with `rc.exe` from the Windows SDK (installed with the
Build Tools). Without it, Feather still builds, just without the icon.

If the build fails at the link step with `LNK1104` because this folder's path is very long,
point the build output at a short folder first:

```powershell
$env:CARGO_TARGET_DIR = "C:\build\feather"
```

Run the tests with `cargo test`.

Debug builds (`cargo build` without `--release`) keep their own profile in
`%LOCALAPPDATA%\Feather Dev` (or the folder in the `FEATHER_DATA_DIR` environment variable) and
never take links meant for an installed Feather, so you can test next to the Feather you use.

## Project layout

| Path | What it is |
| --- | --- |
| `src/main.rs` | Window, tabs, commands, memory saver, session |
| `src/engine.rs` | WebView2 hooks: navigation rules, pop-ups, shortcuts, sleep, memory |
| `src/nav.rs` | Address bar input and the navigation safety rules (with tests) |
| `src/pages.rs` | Serves the toolbar and Feather's own pages, with security headers |
| `src/ads.rs`, `src/ads/` | The ad blocker: its rules (with tests), the list of ad networks, and the "no ad today" answers |
| `src/store.rs` | Settings, bookmarks, history, downloads, saved tabs |
| `src/smooth_video.js` | Picks a video format your graphics chip can decode (YouTube only) |
| `ui/` | Toolbar and internal pages (HTML, CSS, JavaScript) |
| `logo/` | The logo: SVGs, the app icon, `feather.ico`, and the scripts that draw them |
| `src/instance.rs` | One Feather at a time: hands links to the Feather already running |
| `setup/main.rs` | Feather Setup: its window, and the silent and packing modes |
| `setup/system.rs` | What Setup does: copy, shortcuts, Windows registration, uninstall (with tests) |
| `setup/ui.html` | Setup's screens (install, progress, done, uninstall, error), light and dark |
| `make-installer.ps1` | Builds `FeatherSetup.exe` |
| `build.rs`, `feather.rc`, `setup/setup.rc` | Embed the icon, file details (and Setup's manifest) into each program |

## License

Feather is open source under the [MIT License](LICENSE): you may use, copy, change and share it,
including in your own projects, as long as the copyright notice and license text come along. It
comes with no warranty. The license text is also built into Feather (its About page) and named
in both programs' file details (right-click > Properties > Details). The WebView2 engine it runs on is Microsoft's and comes with Windows; it
isn't part of Feather.
