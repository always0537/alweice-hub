# Alweice Agent Hub

One browser window for the coding-agent conversations running on your machines. The agents are still their vendors' own CLIs; the Hub is a chat front end that talks to them through their structured interfaces.

> Early stage: only the machine the Hub runs on is supported for now.

## What it does

- **Agent settings** scans the machine for supported agents (Claude Code, Antigravity CLI) and lets you register them under names of your choice. Claude Code can be registered once per config folder, so each account gets its own entry.
- **New conversation** starts a registered agent in a working folder of your choice. Replies stream in; when the agent asks for permission, asks you a question, or proposes a plan, the conversation stops at **Needs you** until you answer.
- Models and permission modes come from the agent itself and can be switched mid-conversation.
- Conversation content is read from the agent's own records (Claude Code's transcripts, ACP `session/load`), so what you continue in a terminal shows up in the Hub too. **Resume conversation** picks an ended conversation back up.
- The Hub stores only the list of registered agents and conversations, in `~/.alweice-agent-hub/hub.db` (SQLite). It never writes to an agent's config folder.
- English and Traditional Chinese UI; Monokai and light themes.

Agents that speak [ACP](https://agentclientprotocol.com) (Antigravity CLI) go through one shared ACP client. Claude Code has no ACP, so it goes through the official [Claude Agent SDK](https://docs.claude.com/en/api/agent-sdk/overview) and is translated into the same shape.

## Requirements

- Node.js 25 or later (the server runs TypeScript directly and uses `node:sqlite`)
- At least one supported agent CLI installed and signed in

## Run

```bash
npm install
npm run dev                  # http://localhost:7800
npm run build && npm start   # production: serves dist/ and the API on 127.0.0.1:7800
```

The dev server listens on all interfaces so you can look at it from a phone, but **other devices can only read**: the API can start agents, which means running commands on this machine. To allow changes from the local network, start it with `HUB_ALLOW_LAN=1 npm run dev`.

`npm start` binds to 127.0.0.1 only. To reach it from elsewhere, put your own tunnel or reverse proxy (with authentication) in front of it.

The Hub has no login, so it refuses requests that don't look like its own: a Host other than an IP address, `localhost` or the machine's name (`<name>` or `<name>.local`), and changes sent by a page on another origin. If a reverse proxy serves it under a domain name, list that name in `HUB_ALLOWED_HOSTS` (comma-separated).

## Install a package

`npm run package` builds the packages for every platform in `release/` (each bundles Node.js, so the machine needs nothing else besides the agents), plus `SHA256SUMS`:

```bash
npm run package                       # all targets
node scripts/package.ts linux-x64     # win-x64, linux-x64, linux-arm64, darwin-x64, darwin-arm64
```

| Target | Files |
| :--- | :--- |
| Windows | `alweice-hub-<version>-win-x64.exe`, an installer (needs [Inno Setup 6](https://jrsoftware.org/isinfo.php) to build, so Windows only) |
| Linux, macOS | `alweice-hub-<version>-<target>.tar.gz` and the desktop app `alweice-hub-desktop-<version>-<target>.tar.gz` (the macOS desktop app can only be built on a Mac) |

**Windows:** run the installer. It installs into `%LOCALAPPDATA%\Programs\AlweiceHub` without admin rights, adds a login entry under `HKCU\...\Run` and starts the Hub. Two options, both on by default: the desktop app, and adding `alweice-hub` to PATH. Run it again to update; uninstall it from Settings > Apps (your data stays). Silent install: `/VERYSILENT`, and `/MERGETASKS="!desktop"` for the Hub only.

**Linux and macOS:** unpack it and run `./install.sh`. It installs into `~/.local/share/alweice-hub` without sudo, links `~/.local/bin/alweice-hub`, and registers a user service (systemd `--user` or launchd) so the Hub starts when you log in. For the desktop app, put the desktop archive next to the unpacked folder and run `./install.sh --with-ui`: on Linux it goes into the same folder with an applications-menu entry, on macOS into `~/Applications`. `uninstall.sh` in the install folder removes both.

```bash
alweice-hub status     # running? starts at login?  (--json for scripts)
alweice-hub open       # start if needed and open http://127.0.0.1:7800
alweice-hub start | stop | restart
alweice-hub uninstall  # stop and remove the login entry; your data stays in ~/.alweice-agent-hub
```

On Linux the bundled Node.js needs `libatomic1`, and a user service stops when you log out unless lingering is on (`loginctl enable-linger`). The Linux desktop app runs with `--no-sandbox`: Chromium's sandbox helper would need root to set up, and the window only shows this machine's Hub.

## Desktop app

An optional window with a tray icon around the same Hub. It starts the Hub if it isn't running and shows `http://127.0.0.1:7800`; closing the window keeps the Hub running, and the tray menu can quit the app alone or stop the Hub too. It looks for the Hub where the installer puts it (`%LOCALAPPDATA%\Programs\AlweiceHub` on Windows, `~/.local/share/alweice-hub` elsewhere); `npm run desktop` uses this repo instead.

```bash
npm run build && npm run desktop   # needs dist/ for the UI
npm run desktop:pack               # unpacked app in release/desktop/
```

## Adding an agent

Each agent is one module in `server/agents/` implementing `AgentAdapter` (`server/agents/types.ts`), listed in `server/agents/index.ts`. An agent with ACP support only needs to say how to launch it; see `agy.ts`.

## Translations

UI text lives in `src/locales/`. Add a key to every locale file; the server sends message keys, never display text.

## License

[MIT](LICENSE)
