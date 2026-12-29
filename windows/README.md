<div align="center">

<img src="src-tauri/icons/128x128.png" width="96" alt="Oczi icon">

# Oczi for Windows

**No notch on a PC — so Oczi lives at the top of your screen instead.**

Chat through **DeepSeek, Gemini or Claude** — the Gemini key is free — drop a file, keep an eye on your services, without leaving what you're doing.

![Windows 10/11](https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows)
![Tauri 2](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-backend-000?logo=rust)
![License: MIT](https://img.shields.io/badge/license-MIT-green)

<img src="../docs/island-card.jpg" alt="The Oczi card: Oczi, her service pills and the chat field" width="640">

</div>

---

## Install

Download **`Oczi-Windows-0.6.9-setup.exe`** from
[Releases](https://github.com/Adamowyy/oczi/releases/latest). It installs for the current
user only — no admin prompt.

Not code-signed yet, so expect a SmartScreen warning (*More info → Run anyway*), or
[build it yourself](#build-it-yourself).

## Using it

| What you do | What happens |
|---|---|
| Move the mouse to the very top centre | Oczi peeks out |
| Click the small island | It opens |
| Click Oczi | She gets annoyed. Three times and she goes dizzy |
| Rest the pointer on Oczi for two seconds | Hearts |
| Drag a file onto the island | Oczi swallows it and offers to answer questions about it |
| `Alt+R` / `Ctrl+Shift+S` / `Ctrl+Shift+P` | Island / screen snip / pin a piece of the screen |
| `Esc` | Closes the island |
| Tray icon | Open, Settings…, Pause, Quit |

The UI is English by default; **Settings → General → Language** switches it to Polish.

## Settings

The window has **Internet**, **Terminal**, **Integrations** and **General**, plus a section
named after the chosen provider (**DeepSeek**, **Gemini** or **Claude**).

- **Provider**: your own API key and the model. Gemini's key from
  [Google AI Studio](https://aistudio.google.com/apikey) is free; DeepSeek and Claude are paid
  per use. Keys live in the Windows Credential Manager, are sent to that provider alone, and
  never reach the web view. On Gemini's unpaid quota Google may use what you send; inside the
  EEA the paid data terms apply instead. Read their terms before sending anything private.
- **Internet**: with DeepSeek this section is gone. Search runs on DeepSeek's own server on
  every turn; when the server refuses, the app walks its keyless chain — DuckDuckGo, Brave,
  Bing, Wikipedia, Steam. Gemini keeps the section and its switch.
- **Terminal**: off by default, and two clicks to turn on. `run_terminal` runs a command
  through `cmd.exe` and waits for it, `terminal_job` starts a long one whose output goes to a
  log, `terminal_output` reads that log and `terminal_kill` stops it. Every command is written
  to the log before it runs, output handed to the model is clipped, and jobs die with the app.
  The prompt asks the model to prefer read-only commands and to ask before anything
  destructive — a strong hint, not a sandbox. No sandbox.
- **Integrations**: up to six tools. The first four are the capsules on the home card; up to
  six fit in the Tools card, draggable to reorder. Each key stays in the Credential Manager.
- **General**: the three hotkeys, language, **Game mode**, **Top edge**, **Animation**,
  **Island lives on**.

A lookup that comes back empty or blocked is answered in one line as unchecked. Search
results and page text are treated as untrusted data, and `fetch_url` refuses loopback and
LAN addresses. A dropped file is inlined as text, so the chat can read code, logs and
configs; images and PDFs are named, not attached.

No telemetry. The only network requests Oczi makes are to the services you configure.

## Build it yourself

You need [Rust](https://rustup.rs), [Node 20+](https://nodejs.org), and the **MSVC build
tools** (Visual Studio Build Tools with "Desktop development with C++"). WebView2 ships with
Windows 10/11.

```powershell
cd windows
npm install
npm run tauri dev      # live-reloading development build
npm run pack           # builds the installer and drops it in windows/release/
```

Without the MSVC build tools the GNU toolchain works too: rustup with the
`x86_64-pc-windows-gnu` host plus a MinGW-w64 GCC (WinLibs, **MSVCRT** runtime). Nothing
else is needed — `windows/.cargo/config.toml` carries the one linker flag that build needs,
scoped to that target so MSVC builds ignore it.

`npm run dev` alone serves the front end in an ordinary browser, and
`dev/upload-preview.html` replays the file-drop choreography on a loop. Neither ships in the
app.

`npm run pack` leaves two files in `windows/release/`: the versioned installer and the same
file under the rolling name `Oczi-Windows-setup.exe`.

Installing is optional: `target/release/oczi.exe` runs on its own. No taskbar window, no
console — the island at the top of the screen and the tray icon are the whole app.

The app icon and tray icon are drawn in code from Oczi's own outline in `src/bot/skin.ts`:

```powershell
npm run icons          # regenerates src-tauri/icons from scripts/gen-icons.mjs
```

### Layout

```
windows/
  src/                 island front end (TypeScript, no framework)
    bot/               Oczi: her skin, the character engine, the greeting
    island/            state machine, hooks, integrations
    views/             every island view
    settings/          the settings window
  src-tauri/           Rust backend: window, chat client, pollers
  scripts/             icon generator
```

### Log

`%LOCALAPPDATA%\Oczi\oczi.log` — drag/drop, snips, commands, poller problems. It stays on
your machine.

## Notes

- **Claude Code** and **Hermes Agent** sessions show live through hooks the tool installs
  itself (Claude's go into `~/.claude/settings.json` with a dated backup first; Hermes gets a
  small plugin, `hermes plugins enable oczi`).
- Not in this version: sending a file by email, dragging Oczi onto a window to attach it as
  context, and jumping to a specific terminal window.
- Cal.com shows the next bookings as a list rather than a calendar view.
- Licence: the code is MIT (see the root [LICENSE](../LICENSE)); the Oczi name, the Oczi
  character and the icon are reserved ([LICENSE-ASSETS.md](../LICENSE-ASSETS.md)).
