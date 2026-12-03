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

## Adding an agent

Each agent is one module in `server/agents/` implementing `AgentAdapter` (`server/agents/types.ts`), listed in `server/agents/index.ts`. An agent with ACP support only needs to say how to launch it; see `agy.ts`.

## Translations

UI text lives in `src/locales/`. Add a key to every locale file; the server sends message keys, never display text.

## License

[MIT](LICENSE)
