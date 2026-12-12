# COSMIC Clipboard Manager

A lightweight clipboard history manager applet for the [COSMIC desktop environment](https://system76.com/cosmic) by System76.

Monitors your clipboard in real time, stores text and copied-file history in a local SQLite database, and lets you browse and paste from history via a panel popup triggered by clicking the applet icon or pressing `Super+V`.

## Features

- Clipboard history with up to 200 entries
- Copied files (from COSMIC Files, Nautilus, Dolphin…) are kept as files: pasting them from history pastes files again, not a text file with their paths
- The clipboard survives after the Super+V overlay pastes (the overlay keeps serving it in the background until something else is copied)
- Real-time search/filtering
- Automatic deduplication (re-copying the same text moves it to the top)
- Password manager detection (entries with `x-kde-passwordManagerHint` or `x-secret-service-item` MIME types are never stored)
- One-click paste into the previously focused window (via `ydotool`)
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

1. **Install the new binary** (same as above):
   ```bash
   sudo cp target/release/cosmic-clipboard /usr/local/bin/
   ```
2. **Confirm which binary runs:** In a terminal, run `cosmic-clipboard --version`. You should see `cosmic-clipboard 0.2.0`. If you see a different version or the command is not found, the panel may be using a different path (e.g. a system package in `/usr/bin`). Install over that path or ensure `/usr/local/bin` comes first in your session `PATH`.
3. **Kill the old applet process** so the panel starts a fresh one that loads the new binary:
   ```bash
   pkill -x cosmic-clipboard
   ```
4. **Re-add the applet** if it disappeared: COSMIC Settings → Desktop → Panel → Add Applet → Clipboard History.

If `cosmic-clipboard --toggle` still does nothing, run it from a terminal and check the message. If it prints "Failed to toggle popup" and a socket path, the applet is not running. The toggle socket is at `$HOME/.local/state/cosmic-clipboard/cosmic-clipboard.sock`; one process per session binds it (and receives Super+V); other processes on other panels keep running and respond to panel clicks only.

## How it works

- One applet runs per panel (one per monitor). Only one of them watches the clipboard; it holds `~/.local/state/cosmic-clipboard/listener.lock` and the others take over if it exits.
- The watcher uses the `ext-data-control-v1` Wayland protocol directly and only reads offers. For file copies it reads `x-special/gnome-copied-files` or a `text/uri-list` of `file://` URIs; otherwise the best text type.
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

- `RUST_LOG=cosmic_clipboard=info` – toggle, popup open/close, SelectEntry, clipboard set.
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

1. **Add the applet to the panel first** (see above). The applet must be running for the shortcut to work.
2. Open **COSMIC Settings** > **Keyboard** > **Custom Shortcuts**
3. Add a new shortcut:
   - **Name:** Clipboard History
   - **Command:** `cosmic-clipboard --toggle`
   - **Shortcut:** `Super+V`

When pressed, `Super+V` will toggle the clipboard history popup open or closed. You can also run `cosmic-clipboard --toggle` from a terminal or script; it connects to the running applet via a socket and has no effect if the applet is not in the panel.

With multiple screens or panels, each panel runs its own applet process. Only one process can receive the shortcut (the one that bound the toggle socket first). **Clicking the clipboard icon on any panel opens the popup on that screen**; Super+V toggles the “primary” instance only.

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
- [ ] Copy the same text twice -> only one entry in the list (moved to top)
- [ ] Copy 201 items -> oldest is pruned, list stays at 200
- [ ] Select an item -> pastes into the previously focused window
- [ ] Search filters the list correctly
- [ ] Delete an item -> removed from list and database
- [ ] Clear all -> list is empty
- [ ] Applet survives compositor restart
- [ ] Password manager entries are not stored

## Known Limitations

- `ydotool` requires `/dev/uinput` access and the `ydotoold` daemon may need to be running (`systemctl --user enable --now ydotool` on some systems)
- Only plain text clipboard entries are captured (images and rich content are ignored)
- The `Super+V` shortcut requires manual configuration in COSMIC Settings; the applet must be running in the panel for `cosmic-clipboard --toggle` to work
- With multiple panels/screens, each panel has its own process; only one receives Super+V (the one that bound the socket); panel click works on every screen
- History is bounded to 200 entries (configurable in source at `storage.rs`)

## Startup warning: `xdg_toplevel_icon_manager_v1` is not supported

At startup you may see:

```text
WARN winit_wayland::window::state: `xdg_toplevel_icon_manager_v1` is not supported
```

This comes from the Wayland window layer (winit). It means the compositor does not support the optional `xdg_toplevel_icon_manager_v1` protocol, which is used to set application icons on toplevel windows. For a panel applet this has no effect on behavior; the app runs normally. You can ignore the warning or filter it in logs with e.g. `RUST_LOG=winit_wayland=error` (or omit `winit_wayland` from your `RUST_LOG` value).

## License

MIT
