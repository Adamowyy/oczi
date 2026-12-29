<div align="center">

# Oczi for Windows

**Oczi, a tiny crystal that lives at the top of your screen.**

Drop a file, chat with DeepSeek, Gemini or Claude (Gemini's key is free), snap part of the screen, send any app's sound to another speaker with the mixer, or have her check something for you on a schedule. All without leaving what you are doing.

![Windows 10/11](https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows)
![Tauri 2](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-backend-000?logo=rust)

<img src="docs/island-card.jpg" alt="The home card: Oczi on the left, her capsules on the right, and the chat field below" width="640">

</div>

---

## What it does

Oczi sits at the top centre of your screen. A tiny crystal that blinks, glances around and
gets annoyed when poked. She also does small jobs without pulling you out of what you were
doing.

### Sound mixer

Every app that plays sound, in one panel.

- Each app shows its icon, its own volume and a mute button.
- Drag an app onto an output card to send only that app there.
- Keep Spotify in your headphones while the game plays on the speakers.
- Turn one loud browser tab down, or mute it, without touching the rest.
- Two outputs show as cards; the arrow opens the others.
- Drag output cards to change their order.
- Press an output's speaker button to set that output's own volume.
- Windows remembers where each app plays, even after a reboot.

### Scheduled checks

Something you want looked up regularly, checked for you at the time you name.

- Ask in chat: what to look up, and how often. She plans the search herself.
- At that moment she searches the live web, and a card brings you the short answer.
- The whole answer fits the card — nothing is cut off at the end.
- The card waits until you click **OK**, so it is still there when you come back to the screen.
- Repeats daily, on working days, weekly, monthly, or every few minutes.
- Ask her what a check found last; she keeps the latest result.
- Runs on the same live search as chat, and needs no extra key or file on disk.

### Everything else

- **Files**: drop a PDF, spreadsheet or log on her and ask about it. She reads it and answers. The original stays untouched.
- **Chat**: use DeepSeek, Gemini or Claude with your own key. Gemini's key is free. She remembers the conversation.
- **Reminders**: ask in chat. A card appears on time with **OK** and **+10 min**. Repeat daily, on working days or weekly.
- **Routines**: say what to do and when. She opens apps, pages or music, or closes a process, on schedule. For a scheduled look-up, see **Scheduled checks** above.
- **Screen capture**: drag part of the screen onto your next question, or paste a screenshot with `Ctrl+V`.
- **Pinned screenshots**: `Ctrl+Shift+P` keeps part of the screen above other windows, on any monitor.
- **Health**: one click checks load, logs, disks, startup and crashes. It scores your PC and says what to fix first.
- **Debloat**: tick built-in Windows packages to remove. The result shows what actually went.
- **Cleanup**: clear the temp folder, the Recycle Bin and caches that apps and browsers rebuild. Each row shows its size, what was freed and what stayed in use.
- **Watch**: record 15 or 30 minutes of a freeze. It saves which process was busy then, so the next hang has a name.
- **Game prices**: type a game title. See the cheapest key next to Steam's price, plus both record lows.
- **Out of the way**: hides as a thin line at the top. `Alt+R` opens her; `Ctrl+Shift+S` snips.
- **Animation**: on by default — her eyes follow the cursor, she blinks, and three stars orbit her; the little characters in the pills move too. Settings → General turns them still.
- **Private**: no account and no telemetry. Keys stay in the Windows Credential Manager.
- **English or Polish**: one setting away.
- **Terminal**: off by default. Turn it on and chat can run commands on your PC.

### Capsules and tools

The home card holds up to four capsules, each with a little coloured Oczi.

- **PC**: Health, Debloat and Cleanup, plus CPU and GPU load, temperatures when available, RAM, disk and battery.
- **Music**: what Windows is playing, with play/pause, skip and a volume slider for that app.
- **Games**, **Claude**, **Hermes**, **Stripe**, **n8n**, **GitHub**, **Vercel**, **Resend**, **Notion**, **Cal.com**.

PC and Music need no key and start switched on. Settings takes up to six tools. Open the
**Tools** card to see them all; drag tiles to reorder, and the first four become the home
capsules.

### Coding agents

- **Claude** shows Claude Code sessions live. The card adds Oczi's hooks once, with a dated backup first. Your own hooks stay untouched.
- It lists each session, its project, its current step and how many files it edited.
- **Hermes** does the same for Hermes Agent through a small plugin. It also shows when Hermes waits for an approval.
- A hook that cannot reach Oczi exits in under a second and never blocks the agent.
- Claude also works as a chat provider: pick it in Settings and paste an Anthropic API key.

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

Download **`Oczi-Windows-0.6.9-setup.exe`** from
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
