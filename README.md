<div align="center">

# Oczi for Windows

**Oczi, a tiny crystal that lives at the top of your screen.**

Chat with DeepSeek, Gemini or Claude (Gemini's key is free), drop a file, snap part of the screen, send an app's sound to another speaker, or have her check something on a schedule. All without leaving what you are doing.

![Windows 10/11](https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows)
![Tauri 2](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-backend-000?logo=rust)

<img src="docs/island-card.jpg" alt="The home card: Oczi on the left, her capsules on the right, and the chat field below" width="640">

</div>

---

## What it does

Oczi sits at the top centre of your screen. A tiny crystal that blinks, glances around and gets annoyed when poked. She also does small jobs without pulling you out of what you were doing.

### Sound mixer

- Every app that plays sound gets a row: icon, its own volume, a mute button.
- Drag an app onto an output to send only that app there — Spotify in headphones, the game on the speakers.
- Two outputs show as cards, the arrow opens the rest, drag the cards to reorder.
- The speaker button on an output sets that output's own volume.
- Windows remembers where each app plays, even after a reboot.

### Scheduled checks

- Ask in chat what to look up and how often; she plans the search herself.
- At the set time she searches the web and a card brings the short answer, whole and waiting until you click **OK**.
- Daily, working days, weekly, monthly or every few minutes. Ask what a check found last and she tells you.
- Same live search as chat, no extra key.

### Everything else

- **Files**: drop a PDF, spreadsheet or log on her and ask. She reads it; the original stays untouched.
- **Chat**: DeepSeek, Gemini or Claude with your own key. Gemini's is free. She remembers the conversation.
- **Reminders and routines**: ask in chat. A card comes up on time with **OK** and **+10 min**, or she opens apps, pages or music, or closes a process, at the time you name.
- **Screenshots**: drag part of the screen onto your next question, paste one with `Ctrl+V`, or pin one above other windows with `Ctrl+Shift+P`.
- **PC**: Health scores the machine and says what to fix first, Debloat removes ticked built-in packages, Cleanup empties temp, Recycle Bin and caches, Watch records a freeze with the process that was busy.
- **Game prices**: type a title. Cheapest key beside Steam's price, plus both record lows.
- **Out of the way**: hides as a thin line at the top. `Alt+R` opens her, `Ctrl+Shift+S` snips.
- **Animation**: her eyes follow the cursor and three stars orbit her. Settings → General turns it off.
- **Private**: no account, no telemetry. Keys stay in the Windows Credential Manager.
- **English or Polish**: one setting away.
- **Terminal**: off by default. Turn it on and chat can run commands on your PC.

### Capsules and tools

The home card holds up to four capsules, each with a little coloured Oczi.

- **PC**: Health, Debloat and Cleanup, plus CPU and GPU load, temperatures, RAM, disk and battery.
- **Music**: what Windows is playing, with play/pause, skip and a volume slider for that app.
- **Games**, **Claude**, **Hermes**, **Stripe**, **n8n**, **GitHub**, **Vercel**, **Resend**, **Notion**, **Cal.com**.

PC and Music need no key and start switched on. Settings takes up to six tools; drag tiles in **Tools** to reorder, and the first four become the home capsules.

### Coding agents

- **Claude** shows Claude Code sessions live: project, current step, files edited. It installs Oczi's hooks once, with a dated backup first, and leaves your own hooks untouched.
- **Hermes** does the same through a small plugin, and also shows when Hermes waits for an approval.
- A hook that cannot reach Oczi exits in under a second and never blocks the agent.
- Claude also works as a chat provider: pick it in Settings and paste an Anthropic API key.

The runtime, the terminal, the log and the layout are in [`windows/README.md`](windows/README.md).

## Screenshots

Sample data in these shots.

<table>
<tr>
<td width="50%" valign="top"><img src="docs/tools.jpg" alt="The Tools card: six tools, each with a little coloured Oczi, dragged to reorder" width="100%"><br>
<em>Tools: up to six, drag a tile to reorder, the first four are the capsules.</em></td>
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
WebView2 is already there, and the installer offers it if it is missing.

The installer is **not code-signed**, so SmartScreen may warn (*More info → Run anyway*).
Build it from source if that bothers you.

On first run Oczi asks for a key: **DeepSeek**, **Gemini** or **Claude** (an Anthropic key from
[platform.claude.com](https://platform.claude.com/keys/api-keys)). **Gemini** is the free one, from
[Google AI Studio](https://aistudio.google.com/apikey): no card, no billing. **DeepSeek** and
**Claude** are paid per use. Without a key she can still sit there and look pretty.

## Game prices and GG.deals

The **Games** pill needs a free API key from [gg.deals](https://gg.deals/settings/)
(Settings → Integrations) and a region code (`pl`, `de`, `gb`, `us`…). The region picks the
currency; `pl` gives zloty, and without a region the API answers in dollars. Free keys are
for personal, hobby and open-source use, so Oczi links back to the game's GG.deals page, as
their terms ask. The card reads only GG.deals' `prices/by-steam-app-id` and Steam's store
search. Nothing is scraped, and nothing about your library leaves the machine.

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
