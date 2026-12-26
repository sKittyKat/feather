# Feather Browser progress

A simple to-do list of everything this project needs, kept up to date as the work goes.
Statuses: Not Started, In Progress, Completed. The completion time is recorded when a task is marked done.

Updated 2026-12-27 03:40 · 88 completed · 1 in progress · 0 not started

## To do

| # | Task | Status | Completed |
|---|------|--------|-----------|

## Setup

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 1 | Install Rust toolchain | Completed | 2026-12-14 21:26 |
| 2 | Scaffold Cargo project | Completed | 2026-12-14 22:11 |

## Browser core

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 3 | Window and tab management (one shared WebView2 engine) | Completed | 2026-12-14 22:11 |
| 4 | Toolbar UI: tab strip, address bar, buttons | Completed | 2026-12-14 22:11 |
| 5 | Address bar: URL or search, suggestions from history and bookmarks | Completed | 2026-12-14 22:11 |

## Features

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 6 | New tab page | Completed | 2026-12-14 22:11 |
| 7 | Bookmarks (star, Ctrl+D, bookmarks page) | Completed | 2026-12-14 22:11 |
| 8 | History page | Completed | 2026-12-14 22:11 |
| 9 | Downloads and downloads page | Completed | 2026-12-14 22:11 |
| 10 | Settings page (search engine, home page, memory saver) | Completed | 2026-12-14 22:12 |
| 11 | Session restore | Completed | 2026-12-14 22:12 |
| 12 | Keyboard shortcuts | Completed | 2026-12-14 22:12 |
| 13 | Zoom, find in page, print, DevTools, fullscreen | Completed | 2026-12-14 22:12 |
| 14 | Incognito tabs | Completed | 2026-12-14 22:12 |

## Memory saver

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 15 | Lean engine flags (no spare renderer, no background services) | Completed | 2026-12-14 22:12 |
| 16 | Background tabs: low memory target, then suspend | Completed | 2026-12-14 22:12 |
| 17 | Unload idle tabs, lazy-load restored tabs | Completed | 2026-12-14 22:12 |
| 18 | Compress working set when minimized | Completed | 2026-12-14 22:12 |
| 19 | RAM meter in toolbar | Completed | 2026-12-14 22:12 |

## Release

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 20 | Release build tuned for size | Completed | 2026-12-14 22:14 |
| 21 | Test run of the browser | Completed | 2026-12-14 22:14 |
| 22 | README with features and shortcuts | Completed | 2026-12-14 22:12 |
| 54 | Keep the user name and folder paths out of the shared programs | Completed | 2026-12-15 00:57 |
| 55 | Make the GitHub repository public | Completed | 2026-12-15 00:58 |
| 56 | Publish the v0.1.0 GitHub release with FeatherSetup.exe | Completed | 2026-12-15 00:58 |
| 57 | Add the MIT license | Completed | 2026-12-15 00:59 |
| 58 | Put the MIT license in the programs (About page, file details) and in the release | Completed | 2026-12-15 01:04 |
| 59 | Remove Claude from the GitHub contributors (strip Co-Authored-By lines) | Completed | 2026-12-15 01:08 |
| 72 | Release Feather 0.1.2 (several windows, tab dragging, background music and chat fixes) | Completed | 2026-12-15 12:21 |

## Security

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 23 | Strict tracking prevention + SmartScreen on | Completed | 2026-12-14 22:12 |
| 24 | HTTPS-first: upgrade http, warning page before insecure sites | Completed | 2026-12-14 22:12 |
| 25 | Lock internal pages: CSP, no framing, IPC only from trusted origins | Completed | 2026-12-14 22:12 |
| 26 | Block dangerous schemes and web-to-internal navigation | Completed | 2026-12-14 22:12 |
| 27 | Escape all page text in UI (no XSS) | Completed | 2026-12-14 22:12 |
| 28 | Safe downloads: sanitized names, never auto-open | Completed | 2026-12-14 23:09 |
| 29 | Clear browsing data; no password saving | Completed | 2026-12-14 22:12 |
| 30 | Security review of finished code | Completed | 2026-12-14 23:09 |

## Security fixes and testing

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 31 | Keys typed right after switching back to the window reach the page | Completed | 2026-12-14 23:09 |
| 32 | Alt pressed alone no longer swallows typing | Completed | 2026-12-14 23:09 |
| 33 | Ctrl+L selects the whole address even when it has focus | Completed | 2026-12-14 23:09 |
| 34 | Release build, README and memory figures updated after the security fixes | Completed | 2026-12-14 23:09 |

## Look, logo and heavy sites

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 35 | Restyle the toolbar, tabs and Feather's pages in a minimal macOS style (light, dark, incognito) | Completed | 2026-12-15 00:19 |
| 36 | Remove the Windows title bar: macOS window buttons, drag to move, double-click to maximize, resize from the top | Completed | 2026-12-15 00:19 |
| 37 | Window buttons follow the real foreground window (grey when another app is in front) | Completed | 2026-12-15 00:19 |
| 38 | Design the Feather logo and use it as the app icon, window icon, new tab logo and memory chip | Completed | 2026-12-15 00:19 |
| 39 | Embed the icon and file details in feather.exe (build.rs with rc.exe) | Completed | 2026-12-15 00:19 |
| 40 | Run JavaScript at full speed: drop V8 optimize-for-size (8x faster on allocation-heavy scripts) | Completed | 2026-12-15 00:19 |
| 41 | Smooth YouTube video: use a format the graphics chip can decode | Completed | 2026-12-15 00:19 |
| 42 | Keep tabs that play sound at full memory, and skip the memory flush while playing | Completed | 2026-12-15 00:19 |
| 43 | Check that 3D (WebGL, WebGPU) runs on the main graphics chip at full frame rate | Completed | 2026-12-15 00:19 |
| 44 | No console window in any build | Completed | 2026-12-15 00:19 |
| 45 | Update the README for the new look, logo and heavy-site work | Completed | 2026-12-15 00:19 |
| 46 | Push the project to the sKittyKat GitHub | Completed | 2026-12-15 00:19 |

## Installer

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 47 | Open links from other apps in the running Feather (one Feather at a time) | Completed | 2026-12-15 00:49 |
| 48 | Feather Setup: per-user install, Start menu and desktop shortcuts, register as a browser | Completed | 2026-12-15 00:49 |
| 49 | Installer UI in Feather's macOS style: install, progress, done, uninstall and error screens, light and dark | Completed | 2026-12-15 00:49 |
| 50 | Uninstaller: closes Feather gracefully, optional data removal to the Recycle Bin, removes itself | Completed | 2026-12-15 00:49 |
| 51 | Pack FeatherSetup.exe with a checksum (make-installer.ps1) | Completed | 2026-12-15 00:49 |
| 52 | Test install, update, failure, open-with and uninstall, with the UI and silently | Completed | 2026-12-15 00:49 |
| 53 | Document installing, updating and uninstalling in the README | Completed | 2026-12-15 00:49 |

## Fixes

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 60 | Keep background tabs with a live connection (chat, calls, live feeds) awake, so Discord stays connected | Completed | 2026-12-15 01:29 |
| 61 | Debug builds use their own profile and single-instance name, apart from the installed Feather | Completed | 2026-12-15 01:29 |
| 62 | Build Feather 0.1.1 with the fix | Completed | 2026-12-15 01:29 |
| 63 | Publish Feather 0.1.1 on GitHub | Completed | 2026-12-15 01:35 |
| 68 | Keep live tabs' timers on time in the background (no 1-minute throttling) | Completed | 2026-12-15 12:19 |
| 69 | Optimization pass over windows, tabs and memory saver, keeping live connections | Completed | 2026-12-15 12:19 |
| 71 | Keep YouTube and music playing in background tabs: no sleep in the gap between videos, ads or buffering | Completed | 2026-12-15 12:19 |

## Windows

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 64 | Several windows: each has its own toolbar and tabs, Ctrl+N opens one | Completed | 2026-12-15 12:19 |
| 65 | Drag tabs: reorder in the strip, pull one out into a new window, drop it on another window | Completed | 2026-12-15 12:19 |
| 66 | Tab right-click menu: move to new window, mute, close others; Merge all windows | Completed | 2026-12-15 12:19 |
| 67 | Save and restore every window's tabs | Completed | 2026-12-15 12:19 |
| 70 | Test tab dragging, live connections across windows, and memory | Completed | 2026-12-15 12:19 |

## Sign-ins (0.1.3)

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 73 | Sign-in pop-ups (Google, Facebook, Apple) open linked to their page and close back to it | Completed | 2026-12-15 22:10 |
| 74 | Keep a page awake while its sign-in pop-up is open, and tabs you typed in for 5 minutes | Completed | 2026-12-15 22:10 |
| 75 | Tracking prevention defaults to Balanced (Strict blocked Continue with Facebook) | Completed | 2026-12-15 22:10 |
| 76 | Test every sign-in pattern on a local test site (pop-up, blank pop-up, redirect, email link, incognito) | Completed | 2026-12-15 22:10 |
| 77 | You try a real Shopee sign-in with the new build | In Progress |  |
| 78 | Version 0.1.3, installed on your PC | Completed | 2026-12-15 22:36 |
| 79 | Setup closes Feather without getting stuck, saving every window's tabs | Completed | 2026-12-15 22:36 |

## Downloads

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 80 | Download status indicator in the toolbar, with live progress | Completed | 2026-12-18 13:59 |
| 81 | Fix: Feather froze for 15-30 s while the downloads panel showed progress (engine drag areas turned off; Feather moves the window itself) | Completed | 2026-12-18 13:59 |
| 82 | Release the downloads indicator as 0.1.4 and update your Feather | Completed | 2026-12-18 20:05 |
| 88 | Click a finished download to open it, and polish the downloads list | Completed | 2026-12-27 03:37 |

## Search

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 83 | Find out why SafeSearch is locked (Google locks it by region; not the provider's DNS) | Completed | 2026-12-19 04:58 |
| 84 | SafeSearch setting sent with every search (DuckDuckGo, Brave and Startpage follow it) | Completed | 2026-12-19 05:05 |
| 85 | Version 0.1.5 with the SafeSearch setting, installed on your PC | Completed | 2026-12-19 05:07 |
| 86 | Release 0.1.5 on GitHub | Completed | 2026-12-20 02:42 |

## Ad blocker

| # | Task | Status | Completed |
|---|------|--------|-----------|
| 87 | Ad and pop-up blocker that sites don't notice | Completed | 2026-12-27 03:37 |
| 89 | Release the ad blocker and clickable downloads as 0.1.6, and update your Feather | Completed | 2026-12-27 03:40 |