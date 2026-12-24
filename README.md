# COSMIC Clipboard Manager

A lightweight clipboard history manager applet for the [COSMIC desktop environment](https://system76.com/cosmic) by System76.

Monitors your clipboard in real time, stores text, image and copied-file history in a local SQLite database, and lets you browse and paste from history via a panel popup triggered by clicking the applet icon or pressing `Super+V`.

## Features

- Clipboard history with up to 200 entries
- Copied images (PNG, JPEG) are kept with a thumbnail and pasted back as images
- Copied files (from COSMIC Files, Nautilus, Dolphin…) are kept as files: pasting them from history pastes files again, not a text file with their paths
- The clipboard survives after the Super+V overlay pastes (the overlay keeps serving it in the background until something else is copied)
- Real-time search/filtering
- Automatic deduplication (re-copying the same text moves it to the top)
- Password manager detection (entries with `x-kde-passwordManagerHint` or `x-secret-service-item` MIME types are never stored)
- One-click paste into the previously focused window (via `ydotool`): Ctrl+V, or Ctrl+Shift+V when that window is a terminal (found through COSMIC's toplevel-info protocol). Images are always pasted with Ctrl+V
- Per-entry deletion and full history clear
- No network access, no telemetry
- History stored with `600` file permissions

## Prerequisites

### Build Dependencies

```bash
sudo apt install cmake libexpat1-dev libfontconfig-dev libfreetype-dev \
    libxkbcommon-dev libinput-dev libudev-dev pkg-config
```

### Runtime Dependencies

**ydotool** (for automatic paste simulation):

```bash
sudo apt install ydotool
```

`ydotool` requires access to `/dev/uinput`. If paste simulation does not work, run the following and then **log out and back in**:

```bash
sudo usermod -aG input $USER
sudo tee /etc/udev/rules.d/60-uinput.rules <<< 'KERNEL=="uinput", GROUP="input", MODE="0660"'
```

If `ydotool` is not installed or `/dev/uinput` is inaccessible, the applet will fall back to copying the selected entry to the clipboard and displaying a notification to press `Ctrl+V` manually.

## Build

```bash
cargo build --release
```

The binary is produced at `target/release/cosmic-clipboard`.

## Install

```bash
# Copy the binary
sudo cp target/release/cosmic-clipboard /usr/local/bin/

# Install the desktop entry for COSMIC panel discovery
sudo cp data/dev.crates.CosmicClipboard.desktop /usr/share/applications/
```

## Updating after a rebuild

After you rebuild and reinstall the binary, the panel may still be running the old process. To use the new build:

1. **Install the new binary.** A plain `cp` over the running binary fails with "Text file busy", so copy next to it and rename:
   ```bash
   sudo cp target/release/cosmic-clipboard /usr/local/bin/cosmic-clipboard.new
   sudo mv /usr/local/bin/cosmic-clipboard.new /usr/local/bin/cosmic-clipboard
   ```
2. **Confirm which binary runs:** In a terminal, run `cosmic-clipboard --version`. You should see `cosmic-clipboard 0.2.0`. If you see a different version or the command is not found, the panel may be using a different path (e.g. a system package in `/usr/bin`). Install over that path or ensure `/usr/local/bin` comes first in your session `PATH`.
3. **Kill the old applet process** so the panel starts a fresh one that loads the new binary:
   ```bash
   pkill -x cosmic-clipboar   # process names are cut to 15 characters
   ```
4. **Re-add the applet** if it disappeared: COSMIC Settings → Desktop → Panel → Add Applet → Clipboard History.

A Super+V overlay that already pasted may still be running in the background (it serves the clipboard until something else is copied); it exits on the next copy, or kill it too.

## How it works

- One applet runs per panel (one per monitor). Only one of them watches the clipboard; it holds `~/.local/state/cosmic-clipboard/listener.lock` and the others take over if it exits.
- The watcher uses the `ext-data-control-v1` Wayland protocol directly and only reads offers. For file copies it reads `x-special/gnome-copied-files` or a `text/uri-list` of `file://` URIs; otherwise the best text type, and an image only when no text is offered.
- A file entry is restored with `x-special/gnome-copied-files` (always `copy`, never `cut`), `text/uri-list` and plain-text paths.
- `cargo run --example live_probe` checks offering and reading back a file entry on a live session (it replaces the current clipboard).

## Debugging / Logging

**By default no log file is created.** The app only writes to a log file when you set the environment variable `COSMIC_CLIPBOARD_LOG` (this is not an XDG variable).

### Where logs go when enabled

- **If you set `COSMIC_CLIPBOARD_LOG`:**  
  Log file path is:
  - **`~/.local/state/cosmic-clipboard/cosmic-clipboard.log`** (Linux, typical)
  - or `~/.local/share/cosmic-clipboard/cosmic-clipboard.log` if your system has no state directory

- **If you set `COSMIC_CLIPBOARD_LOG=/some/path.log`:**  
  Logs go to that path (e.g. `COSMIC_CLIPBOARD_LOG=/tmp/cosmic-clipboard.log` so you can `tail -f /tmp/cosmic-clipboard.log`).

### Enabling logs for the panel applet

The applet is started by the session, so it only sees environment variables that are set for your user session. Set them before the session starts:

1. Create a config snippet (if the directory does not exist, create it):
   ```bash
   mkdir -p ~/.config/environment.d
   ```
2. Create `~/.config/environment.d/cosmic-clipboard.conf` with:
   ```
   COSMIC_CLIPBOARD_LOG=/tmp/cosmic-clipboard.log
   RUST_LOG=cosmic_clipboard=info
   ```
   Using `/tmp/cosmic-clipboard.log` makes the log easy to find; use `1` instead of the path to use the default `~/.local/state/cosmic-clipboard/cosmic-clipboard.log`.

3. **Log out and log back in** (or reboot) so the session restarts and the applet is launched with these variables.

4. After that, when the applet runs from the panel, logs will appear in the chosen file. For example:
   ```bash
   tail -f /tmp/cosmic-clipboard.log
   ```

If your system does not use `~/.config/environment.d/`, set the same variables in whatever mechanism your distro uses for user session environment (e.g. `~/.profile`, `~/.xsession`, or a desktop-specific config).

### Log levels

- `RUST_LOG=cosmic_clipboard=info` – which instance watches the clipboard, popup/overlay open/close, SelectEntry, clipboard set.
- `RUST_LOG=cosmic_clipboard=debug` – more detail. No clipboard *content* is ever written to the log.

### Run from terminal (quick test)

To see logs without changing session env:

```bash
RUST_LOG=info COSMIC_CLIPBOARD_LOG=/tmp/cosmic-clipboard.log cosmic-clipboard
```

Then in another terminal: `tail -f /tmp/cosmic-clipboard.log`. The app will float (not in the panel) because it was not started by the panel.

## Adding to the COSMIC Panel

1. Open **COSMIC Settings** > **Desktop** > **Panel**
2. Click **Add Applet**
3. Find **Clipboard History** in the list and add it

The applet icon (clipboard) will appear in your panel. Click it to open the clipboard history popup.

## Setting Up Super+V Shortcut

COSMIC applets cannot register global keyboard shortcuts directly. To bind `Super+V`:

1. Open **COSMIC Settings** > **Keyboard** > **Custom Shortcuts**
2. Add a new shortcut:
   - **Name:** Clipboard History
   - **Command:** `cosmic-clipboard --toggle`
   - **Shortcut:** `Super+V`

`cosmic-clipboard --toggle` starts a standalone overlay (a layer surface at the top of the screen) that reads the same history database; pressing Super+V again while it is open closes it (via `~/.local/state/cosmic-clipboard/cosmic-clipboard-overlay.sock`). In the overlay, type to search, use ↑/↓ and Enter to paste, Escape to close. The overlay works without the panel applet, but only the applet records new history.

## Usage

- **Click the panel icon** or press **Super+V** to open the history popup
- **Type in the search bar** to filter entries in real time
- **Click an entry** to paste it into the previously focused window
- **Click the delete icon** next to an entry to remove it
- **Click "Clear all"** at the bottom to wipe all history
- **Press Escape** or click outside the popup to close it

## Data Storage

Clipboard history is stored in:

```
~/.local/share/cosmic-clipboard/history.db
```

The database file is created with `600` permissions (owner read/write only). No clipboard contents are ever logged to stdout, stderr, or any file other than this database.

## Manual Test Checklist

- [ ] Copy text in a terminal -> appears in history popup
- [ ] Copy a file in COSMIC Files -> shows as "📄 name"; pick it -> pasting in Files pastes the file, not a text file
- [ ] Paste via Super+V -> `wl-paste` still returns the entry afterwards
- [ ] One copy -> one new row, even with applets on several panels
- [ ] Copy the same text twice -> only one entry in the list (moved to top)
- [ ] Copy 201 items -> oldest is pruned, list stays at 200
- [ ] Select an item -> pastes into the previously focused window
- [ ] Search filters the list correctly
- [ ] Delete an item -> removed from list and database
- [ ] Clear all -> list is empty
- [ ] Applet survives compositor restart
- [ ] Password manager entries are not stored
- [ ] Copy an image in Firefox -> thumbnail in the list, Firefox stays responsive, selecting it pastes the image

## Known Limitations

- `ydotool` requires `/dev/uinput` access; ydotool 1.x also needs the `ydotoold` daemon running (0.1.x works without it, with a small delay)
- Text, PNG/JPEG images and copied files are captured; other image formats and rich content (HTML) are ignored, and text is restored as plain text
- Text over 4 MiB and images over 20 MiB are not stored
- The `Super+V` shortcut requires manual configuration in COSMIC Settings
- History is bounded to 200 entries, of which at most 30 are images (configurable in source at `storage.rs`)

## Startup warning: `xdg_toplevel_icon_manager_v1` is not supported

At startup you may see:

```text
WARN winit_wayland::window::state: `xdg_toplevel_icon_manager_v1` is not supported
```

This comes from the Wayland window layer (winit). It means the compositor does not support the optional `xdg_toplevel_icon_manager_v1` protocol, which is used to set application icons on toplevel windows. For a panel applet this has no effect on behavior; the app runs normally. You can ignore the warning or filter it in logs with e.g. `RUST_LOG=winit_wayland=error` (or omit `winit_wayland` from your `RUST_LOG` value).

## License

MIT
