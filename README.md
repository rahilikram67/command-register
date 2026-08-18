# Command Register

Command Register is a local-first Dioxus desktop app for saving and running repeatable commands on Linux, macOS, and Windows.

## Features

- Separate **Normal** and **Root / Administrator** command libraries
- Single-command and whole-script definitions
- Linux and macOS Bash variants plus Windows PowerShell variants
- Typed runtime inputs with safe, platform-aware shell escaping
- Live stdout/stderr output and cancellation
- Google Drive backup and restore using the private `appDataFolder` scope
- Native OS credential storage for Google OAuth credentials and tokens

## Run locally

Rust 1.85 or newer is required.

### Linux prerequisites

On Debian or Ubuntu:

```bash
sudo apt update
sudo apt install pkg-config libglib2.0-dev libwebkit2gtk-4.1-dev \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

Then run:

```bash
cargo run
```

The optional Dioxus CLI provides hot reload and packaging:

```bash
curl -sSL https://dioxus.dev/install.sh | sh
dx serve --desktop
dx bundle --desktop
```

On macOS, install the Xcode command-line tools. On Windows, install the Rust MSVC toolchain and ensure the WebView2 runtime is available.

## Creating commands

1. Choose the **Normal** or **Root / Administrator** tab.
2. Select **New command**.
3. Choose **Single command** or **Whole script**.
4. Add a Bash definition for Linux/macOS and a PowerShell definition for Windows.
5. Define inputs and reference them with `{{input_key}}`.

Input values are shell-escaped before substitution. If a command intentionally needs shell syntax from an input, put that syntax in the saved command itself rather than in the prompted value.

### Privilege behavior

- **Linux:** the app asks for the sudo password immediately before execution. It passes the password only to `sudo -S` through stdin and zeroes its Rust-owned memory afterward.
- **macOS:** the system administrator dialog is displayed through AppleScript.
- **Windows:** User Account Control (UAC) is displayed. Windows does not expose a root password.

The app itself should always run as the normal desktop user. Commands saved in this application are executable code; only import or restore backups you trust.

## Google Drive setup

1. Open the [Google Cloud Console](https://console.cloud.google.com/).
2. Create or select a project and enable the **Google Drive API**.
3. Configure the OAuth consent screen.
4. Create an OAuth client with application type **Desktop app**.
5. Open **Backups** in Command Register and enter the client ID and client secret.
6. Complete authorization in the browser.

Command Register requests only `https://www.googleapis.com/auth/drive.appdata`. Backups are stored as `command-register-backup.json` in Google's hidden application-data folder, so the app cannot access normal Drive files.

Backups contain command definitions, scripts, input schemas, and non-secret settings. They do not contain root passwords, prompted values, OAuth tokens, or execution output.

Google credentials and tokens are stored in:

- Linux: Secret Service
- macOS: Keychain
- Windows: Credential Manager

On Linux, a Secret Service provider such as GNOME Keyring or KWallet must be running.

## Local data

Non-secret data is stored as an atomically replaced JSON file in the platform application-data directory:

- Linux: `$XDG_DATA_HOME/commandregister/CommandRegister/commands.json` (or under `~/.local/share`)
- macOS: `~/Library/Application Support/dev.CommandRegister.CommandRegister/commands.json`
- Windows: `%LOCALAPPDATA%\\CommandRegister\\CommandRegister\\data\\commands.json`

## Verification

Core logic and UI compilation can be checked without Linux WebKit development packages:

```bash
cargo check --no-default-features --lib
cargo test --no-default-features --lib
```

For the complete desktop target:

```bash
cargo check
cargo clippy --all-targets
```

## Current limitations

- Elevated Windows output is not returned by the UAC process API; the app reports its completion status.
- Cancellation is best-effort. An OS authorization prompt or already-elevated descendant may need to be closed separately.
- Google Drive keeps the latest backup snapshot. Version history, scheduled backups, and additional providers are not included yet.
