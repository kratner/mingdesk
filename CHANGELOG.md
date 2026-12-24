# Changelog

## 0.3.0 (not released yet)

- **Snapshots: bring your desk back after a restart.** Save Snapshot saves which apps are open and where
  their windows sit; Restore starts the ones that aren't open and puts every window back, on its display, minimized
  or maximized as it was, and lists anything that didn't return. MingDesk also keeps one automatically, brought up
  to date every minute, and offers it the next time it opens after a restart. File Explorer and Finder windows reopen on
  their folders. Not saved: what's inside a window, how an app was started, and which
  virtual desktop it was on.
- **Switch between layouts.** A snapshot with a name is a layout: click it under Switch to. When its apps are open
  already the switch is quick: all windows move at once, and those in place stay put. Saving under the same name
  updates it. **Close unused apps**, off by default, then asks apps the layout doesn't have to close; they can
  still ask you to save, and nothing is forced.
  On the Mac the apps quit, except Finder and apps that also have windows on another desktop: only their
  windows in sight close.
- **On the Mac:** a full-screen window goes back to full screen. A Finder window on an empty folder, or on a place
  that isn't one folder (Recents, a search), reopens without it.
- **Settings**, with its first option: start MingDesk when you sign in. Off unless you turn it on. Started that way,
  MingDesk waits in the tray or menu bar, and opens the board only when it has a desk to offer back.
- **Command line and MCP server** (`bin/mingdesk`, `agent/mcp.ts`; Node 22.18 or later): list, search, focus and
  minimize windows, and list, save and restore snapshots, and switch layouts, from a script or an AI agent. They talk to the running
  MingDesk over a local channel only you can write to. Closing windows or apps and deleting snapshots are command line only.

## 0.2.11 (2026-12-09)

- **Rejoins the Four Ounces icon after the hub restarts.** If the Four Ounces hub quit and started again (an update, or sign-in), MingDesk could stay attached to the old one, with its own tray icon showing beside the 4oz icon until MingDesk itself was restarted. It now checks every 10 seconds and moves back under the 4oz icon on its own.

## 0.2.10 (2026-12-07): M1 preview, under the Four Ounces icon

- **Joins the Four Ounces hub** on the Mac and on Windows: while the hub runs, MingDesk is listed under its one
  4oz icon in the menu bar or tray (Open MingDesk, Quit MingDesk) and MingDesk's own icon is hidden. Quit the hub
  and MingDesk's icon comes back. The hub: github.com/kratner/fourounces-hub (0.2.0 or later for Windows).

## 0.2.9 (2026-11-24): M1 preview

- A display that reports no name (a virtual screen, or one caught mid-switch as the lid closes) is called
  "Display N" instead of nothing, and a setup already saved with no name takes its displays' names.

## 0.2.8 (2026-11-24): M1 preview

- **Apps' real icons** in the List and Desk views, on the Mac and Windows, instead of each app's initial. On the
  Mac, the icon Finder shows; on Windows, the app's own icon, and a Store app's logo as the taskbar shows it.
  An app without an icon keeps its initial.
- Windows: Store apps are named as the Start menu names them ("WhatsApp", not "WhatsApp.Root").
- Windows: a minimized window is drawn where it will come back, without the invisible borders around it.

## 0.2.7 (2026-11-23): M1 preview, now on Windows too

- **MingDesk for Windows** (Windows 10 and 11, 64-bit): the first Windows build, an installer next to the .dmg.
  - The List and Desk views show your desk live: every monitor by name, every window front to back, Store
    apps by their own names, minimized windows, and windows on other virtual desktops (dimmed).
  - Click a window to bring it to the front; minimize and close on hover; bring all of an app's windows forward.
  - It lives in the tray: left-click opens the board, right-click for Quit. Closing the board hides it there.
  - No permission to grant. The installer isn't code-signed yet, so SmartScreen asks first: **More info → Run
    anyway**.
  - Export desk saves the Windows version and PC model, and opens File Explorer at the file.
- **Desk view with a mouse** (Windows and Mac): zoomed in, Ctrl+drag, a middle-button drag or a drag on empty
  space moves around, and Ctrl+wheel zooms in smooth 20% steps around the pointer. Trackpads work as before.

## 0.2.6 (2026-11-22): M1 preview

- Desk view: a Zoom slider in the toolbar. Zoomed in, the desk scrolls, with scrollbars, the wheel or two fingers.
- Pinch to zoom works on macOS Mojave too (its WebKit sends Safari's own pinch events).
- Slim, quiet scrollbars everywhere, gold while you hold one.
- The Desk canvas fits a small window (the 2012 MacBook Air's) without the page scrolling.

## 0.2.5 (2026-11-22): M1 preview

- A window titled after its app shows its name once ("Keychain Access", not "Keychain Access: Keychain Access").
- The setup line lists your displays left to right, the way they sit on the desk.

## 0.2.4 (2026-11-22): M1 preview

- On Mojave, the Density and Windows labels no longer touch their sliders.

## 0.2.3 (2026-11-22): M1 preview

- **Tidier on Mojave.** Mojave's WebKit has no spacing between items in a row, so labels ran together
  ("ApplicationsFinder", "Display 12560 × 1440"). The board now adds that spacing itself where it's missing.
  The List view's toolbar no longer lands on the setup bar when the list is long. The Density and Windows
  sliders have a visible track.
- A setup named after its only display no longer says the name twice ("Display 1 Display 1").
- With one display, the List view uses the full width.
- **Export desk** (in the footer) saves every open window and where it sits, with the macOS version and Mac
  model, as a JSON file in Downloads. It's for trying board designs against a real desk: put the file in
  `snapshots/` and open the browser preview with `?snapshot=<file>`. The file holds real window titles, so
  `snapshots/` stays out of git.

## 0.2.2 (2026-11-22): M1 preview

- **Runs on macOS Mojave again.** On a Mojave Mac with its original Safari (12), the board's window stayed
  black: the board was built for Safari 14 and Safari 12 couldn't read it. It's now built for Safari 12, and
  the two newer browser features it used (watching the canvas size, copying the sample desk) have fallbacks.
- If the board ever can't start, its window now says why instead of staying blank.
- **Desk view, easier to read.** Windows are drawn as outlines, so the ones behind show through. A window's
  title appears only where its top-left corner is clear, so titles no longer pile up. Hovering names the window
  under the pointer and outlines it; clicking a spot lists every window stacked there, front to back, then the
  rest of that display, and hovering a row outlines that window. A maximized window's outline no longer loses
  its right and bottom edges.
- **Windows slider** in the toolbar (Desk view): from outlines, which show where every window sits, to solid,
  which shows only what's in front, as before. Remembered on this Mac. The canvas's hint and Fit all now sit on
  the canvas itself, Fit all only once you've zoomed in.

## 0.2.1 (2026-11-22): M1 preview

The first download. (0.2.0 was tagged but never published: the release workflow's final check failed
without saying why. It now names any check that fails.) MingDesk now sees your desk; the ⌥Space switcher, which completes M1, comes next.

- **The desk, live.** Every window on every display and Mission Control desktop, including full-screen spaces,
  kept up to date as windows open, close, move and change, apps come and go, you switch desktops or plug in
  displays.
- **List view:** one section per display (side by side on a wide board): the desktop showing now, other desktops
  and full-screen spaces by name, minimized windows; or grouped by app, with Bring forward. Filter box, density
  slider (Compact / Normal / Large), folding groups. Click to focus; minimize and close on hover.
- **Desk view:** your displays to scale with their windows in stacking order; pinch to zoom, two-finger scroll
  to pan, double-click a display to zoom to it. Windows on other desktops, minimized or hidden behind others are
  chips on each display, collapsing into a scrollable list when there are many.
- **Display setups** (e.g. Home and Office): remembered, renamed, forgotten; a display missing from the current
  setup shows as a ghost.
- **A Dock app:** the Dock icon and ⌘-Tab open the board; standard menus with Quit; the menu-bar icon stays.
- Universal (Apple silicon and Intel), macOS 10.14 Mojave or later; signed with the "MingDesk Dev" certificate.

## 0.1.0 (2026-11-08): M0, skeleton

- Tauri 2 app (Rust core, React board) with the Four Ounces tokens, fonts and a new product icon (two overlapping
  windows on plum).
- Menu bar only: menu-bar icon with Open MingDesk and Quit; no Dock icon; closing the board keeps MingDesk running.
- Accessibility onboarding on the Mac: the board opens by itself while the permission is missing, **Allow access**
  lists MingDesk and opens System Settings at Accessibility, and the board notices the grant without a restart.
- `Platform` trait (PLAN.md §4) with a macOS implementation and a fake for tests; Windows and Linux report that no
  permission is needed.
- Free self-signed "MingDesk Dev" signing (`scripts/dev-cert.sh`, `npm run app`), so the permission survives rebuilds.
- MIT licence.
