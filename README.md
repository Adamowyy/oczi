<div align="center">

# Oczi for Windows

**Oczi, a tiny crystal that lives at the top of your screen.**

Drop a file, chat through DeepSeek, Gemini or Claude (Gemini's key is free), snap a region screenshot, move any app's sound to another output with the mixer, all without leaving what you're doing.

![Windows 10/11](https://img.shields.io/badge/Windows-10%2F11-0078D4?logo=windows)
![Tauri 2](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-backend-000?logo=rust)

<img src="docs/island-card.jpg" alt="The home card: Oczi on the left, her capsules on the right, and the chat field below" width="640">

</div>

---

## What it does

Oczi is a small crystal with three shards orbiting her, sitting at the top centre of the
screen. She follows your cursor with her eyes, gets annoyed when poked, gets dizzy if you
insist, and does the small jobs without pulling you out of what you were doing.

- **Sound mixer**: every app making sound on your PC, in one panel: its own icon, its own volume and a mute. Drag a row onto an output card and only that app moves there, so Spotify plays in your headphones while the game stays on the speakers, and the browser tab that keeps talking drops to 20% or to silence in one click. The outputs fold into two cards, the rest open on an arrow, and you drag them into the order you want. Each output has a speaker button that opens its own volume slider. Windows remembers each routing across a reboot, so the setup stays even without Oczi running.
- **Files**: drop any file on her and ask about it: a PDF, a spreadsheet, a log. She reads it and answers, and the original is only ever copied, never touched.
- **Chat**: DeepSeek, Gemini or Claude with your own key, and the Gemini key costs nothing. Ask about the screen, a file, or nothing in particular; she keeps the conversation.
- **Reminders**: ask in the chat and a card arrives on time with **OK** and **+10 min** on it. Daily, working days or weekly, so nothing slips.
- **Routines**: say what to do and when: open programs, pages, music, close a process. She does it on schedule.
- **The eye**: drag a region of the screen onto your next question, or paste a screenshot from the clipboard with `Ctrl+V`, and she looks at exactly what you meant.
- **Pinned screenshots**: `Ctrl+Shift+P` pins a region on top of every window, on any monitor: a recipe, a log, a reference that stays in sight.
- **Health**: one click reads load, logs, disks, startup and crashes down to the driver, then scores the machine and says what to fix first.
- **Debloat**: the packages Windows brought with it, removed only where you tick, and the result read back so you see what actually went.
- **Cleanup**: the temp folder, the Recycle Bin and the caches apps, browsers and launchers rebuild, each with its size, what was freed and what stayed held open.
- **Watch**: 15 or 30 minutes of every freeze recorded, with the process that was on the processor then, so the next hang has a name.
- **Game prices**: type a title; the cheapest key beside Steam's price, both record lows, before you pay more than you have to.
- **Out of the way**: hides in the top edge as a thin line; `Alt+R` summons her, `Ctrl+Shift+S` snips.
- **Private by design**: no account, no telemetry; your keys live in the Windows Credential Manager.
- **English or Polish**: one setting away.
- **Terminal**: off by default. Switched on, the chat can run commands on your PC: help with code, fixing what is broken, opening a program.

**Capsules and Tools.** On the home card sit up to four capsules, each with its own little
coloured Oczi: **PC** (the three tools above, plus CPU and GPU load, temperatures where the machine reports them, RAM, disk and battery), **Music**
(whatever Windows is playing, with play/pause, skip and a volume slider that turns down the
playing app itself), **Games**, plus **Claude**,
**Hermes**, **Stripe**, **n8n**, **GitHub**, **Vercel**, **Resend**, **Notion** and
**Cal.com**. PC and Music need no key and come switched on. Settings takes up to six tools;
the **Tools** card shows them all with a little Oczi each, dragging a tile reorders the list,
and the first four become the home capsules.

**Coding agents.** **Claude** watches Claude Code sessions live: the card installs Oczi's
hooks into `~/.claude/settings.json` once (a dated backup is taken first, your own hooks are
never touched, and removing them deletes only Oczi's entries) and then shows each session,
its project, what the agent is doing right now and how many files it edited. **Hermes** does
the same for Hermes Agent through a small plugin the card writes into the Hermes profile
(`hermes plugins enable oczi` once), and shows when Hermes waits for an approval. A hook that cannot reach Oczi exits in under a second
and never blocks the agent. Claude is also a chat provider now: pick it in Settings and paste
an Anthropic API key.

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
(Settings → Integrations) and a region code (`pl`, `de`, `gb`, `us`…), which picks the currency , 
`pl` gets zloty, and without a region the API answers in dollars. Free keys are meant for
personal, hobby and open-source use, so Oczi shows the link back to the game's GG.deals page
that their terms ask for. The card reads only GG.deals' `prices/by-steam-app-id` and Steam's
store search; nothing is scraped and nothing about your library leaves the machine.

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
