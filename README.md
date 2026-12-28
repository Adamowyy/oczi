<div align="center">

# Oczi for Windows

**Oczi, a tiny crystal that lives at the top of your screen.**

Drop a file, chat with DeepSeek, Gemini or Claude (Gemini's key is free), snap part of the screen, or send any app's sound to another speaker with the mixer. All without leaving what you are doing.

![Windows 10/11](https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows)
![Tauri 2](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-backend-000?logo=rust)

<img src="docs/island-card.jpg" alt="The home card: Oczi on the left, her capsules on the right, and the chat field below" width="640">

</div>

---

## What it does

Oczi is a small crystal that sits at the top centre of your screen. She blinks, glances
around, gets annoyed when poked, and does small jobs without pulling you out of what you were
doing.

- **Sound mixer**: see every app that makes sound, with its icon, its own volume and a mute. Drag an app onto an output to move only that app there. Play Spotify in your headphones while the game stays on the speakers. Turn a noisy browser tab down or mute it in one click. Two outputs show as cards; open the arrow for the rest. Drag them to reorder. Each output has a speaker button with its own volume. Windows remembers where each app plays, even after a reboot.
- **Files**: drop a PDF, spreadsheet or log on her and ask about it. She reads it and answers. The original file is copied, never changed.
- **Chat**: pick DeepSeek, Gemini or Claude and use your own key. Gemini's key is free. Ask about the screen, a file or anything else; she keeps the conversation.
- **Reminders**: ask in chat and a card appears on time with **OK** and **+10 min**. Repeat daily, on working days or weekly.
- **Routines**: say what to do and when. Open apps, pages or music, or close a process. She does it on time.
- **The eye**: drag a part of the screen onto your next question, or paste a screenshot with `Ctrl+V`. She looks at exactly what you meant.
- **Pinned screenshots**: `Ctrl+Shift+P` pins a part of the screen above other windows, on any monitor. Handy for recipes, logs and references.
- **Health**: one click checks load, logs, disks, startup and crashes. It scores your PC and says what to fix first.
- **Debloat**: remove built-in Windows packages you tick. The result shows what actually went.
- **Cleanup**: clear the temp folder, the Recycle Bin and caches that apps, browsers and launchers rebuild. Each row shows its size, what was freed and what stayed in use.
- **Watch**: record 15 or 30 minutes of a freeze. It saves which process was busy at that moment, so the next hang has a name.
- **Game prices**: type a game title. See the cheapest key next to Steam's price, plus both record lows.
- **Out of the way**: hides as a thin line at the top edge. `Alt+R` opens her; `Ctrl+Shift+S` takes a snip.
- **Private by design**: no account and no telemetry. Keys stay in the Windows Credential Manager.
- **English or Polish**: one setting away.
- **Terminal**: off by default. Turn it on and chat can run commands on your PC, like helping with code or opening a program.

**Capsules and Tools.** The home card shows up to four capsules. Each has a small coloured
Oczi: **PC** (Health, Debloat and Cleanup, plus CPU and GPU load, temperatures when
available, RAM, disk and battery), **Music** (what Windows is playing, with play/pause, skip
and a volume slider for that app), **Games**, or **Claude**, **Hermes**, **Stripe**, **n8n**,
**GitHub**, **Vercel**, **Resend**, **Notion** and **Cal.com**. PC and Music need no key and
are on by default. Settings allows up to six tools. The **Tools** card shows all of them;
drag a tile to reorder, and the first four become the home capsules.

**Coding agents.** **Claude** shows Claude Code sessions live. The card adds Oczi's hooks to
`~/.claude/settings.json` once, with a dated backup first. Your own hooks stay untouched, and
removing them deletes only Oczi's entries. It then lists each session, its project, its
current step and how many files it edited. **Hermes** does the same for Hermes Agent through
a small plugin the card writes into the Hermes profile (`hermes plugins enable oczi` once).
It also shows when Hermes waits for an approval. A hook that cannot reach Oczi exits in
under a second and never blocks the agent. Claude also works as a chat provider: pick it in
Settings and paste an Anthropic API key.

Everything under the hood (the runtime, the terminal, the log, the layout) is in
[`windows/README.md`](windows/README.md).

## Screenshots

<img src="docs/island-card.jpg" alt="The home card: Oczi on the left, her capsules on the right, and the chat field below" width="640">

*The home card: Oczi, the four capsules and the field. Sample data in the shots below.*

<table>
<tr>
<td width="50%" valign="top"><img src="docs/tools.jpg" alt="The Tools card: six tools, each with a little coloured Oczi, dragged to reorder" width="100%"><br>
<em>Tools: up to six, each with a little Oczi; drag a tile to reorder, the first four are the capsules.</em></td>
<td width="50%" valign="top"><img src="docs/vercel.jpg" alt="The Vercel card: the latest deployment, its branch, commit and link" width="100%"><br>
<em>Vercel; the latest deployment with its branch and link.</em></td>
</tr>
</table>

<table>
<tr>
<td width="50%" valign="top"><img src="docs/stripe.jpg" alt="The Stripe card: balance and the latest payments" width="100%"><br>
<em>Stripe; balance and the latest payments.</em></td>
<td width="50%" valign="top"><img src="docs/chat.jpg" alt="The chat: asking which deploy failed today and getting the answer" width="100%"><br>
<em>Chat; the tools answer the same question.</em></td>
</tr>
</table>

<img src="docs/reminder-card.jpg" alt="A reminder card with the text, the due time, and the +10 min and OK buttons" width="640">

*A reminder arrives as its own card.*

## Install

Download **`Oczi-Windows-0.6.8-setup.exe`** from
[Releases](https://github.com/Adamowyy/oczi/releases/latest) and run it. Windows 10 or 11;
WebView2 is already on a normal install, and the installer offers it if it is missing.

The installer is **not code-signed**, so SmartScreen may warn (*More info → Run anyway*).
Build it from source if that bothers you.

Oczi asks for a key on first run (Settings → Chat) and lets you pick the provider:
**DeepSeek**, **Gemini** or **Claude** (an Anthropic API key from
[platform.claude.com](https://platform.claude.com/keys/api-keys)). **Gemini** is the free one:
a key from [Google AI Studio](https://aistudio.google.com/apikey) costs nothing, no card and
no billing. **DeepSeek** and **Claude** are paid per use. Without a key she can still sit
there and look pretty, but she cannot answer anything.

## Game prices and GG.deals

The **Games** pill needs a free API key from [gg.deals](https://gg.deals/settings/)
(Settings → Integrations) and a region code (`pl`, `de`, `gb`, `us`…). The region picks the
currency; `pl` gives zloty, and without a region the API answers in dollars. Free keys are
for personal, hobby and open-source use, so Oczi shows the link back to the game's GG.deals
page, as their terms ask. The card reads only GG.deals' `prices/by-steam-app-id` and Steam's
store search. Nothing is scraped, and nothing about your library leaves the machine.

## Build from source

You need [Rust](https://rustup.rs), [Node 20+](https://nodejs.org), and the **MSVC build tools** (or the GNU toolchain, see the Windows readme).

```powershell
cd windows
npm install
npm run tauri dev      # live-reloading development build
npm run pack           # installer lands in windows/release/
```

## License

The **code** is [MIT](LICENSE), © 2026 Adam Warzecha. The **Oczi name, the Oczi
character and the app icon** are not covered by it, see
[LICENSE-ASSETS.md](LICENSE-ASSETS.md). Forking to ship your own app is welcome;
give it your own name, icon and character.
