<p align="center">
  <img src="web/src/assets/alweice-hub-icon.svg" alt="" width="96">
</p>

<h1 align="center">Alweice Hub</h1>

<p align="center">Use Claude Code, Codex and Antigravity from your browser or your phone.</p>

![A conversation with Claude Code in Alweice Hub: the list of conversations on the left, the agent's work and its answer on the right](docs/images/conversation.png)

Alweice Hub runs on your own computer, next to the coding agents you already have. Start work at your desk, then follow it, answer questions and send the next task from your phone.

- **All your conversations in one place.** Every agent and every project, and you see at once which one needs you. Your phone can notify you.
- **All your machines in one page.** Add a computer over SSH, and use its agents, files and terminals like your own.
- **More than chat.** Edit files, see what changed in Git, and open a terminal beside the conversation.
- **Work that runs without you.** Ask an agent to do a job every morning, or to lead other agents on a bigger task.

## Install

You need Windows 11 (24H2 or later, x64) or Linux (x64 or ARM64), and at least one of these agents, installed and signed in: [Claude Code](https://code.claude.com/docs/en/setup), [Codex CLI](https://developers.openai.com/codex/cli) or [Antigravity CLI](https://antigravity.google).

1. Run the installer. It needs no administrator rights.

   On Windows, in PowerShell:

   ```powershell
   $env:ALWEICE_HUB_WITH_WEB = '1'
   irm https://always0537.github.io/alweice-hub/install.ps1 | iex
   ```

   On Linux, as your own user, not root:

   ```sh
   curl -fsSL https://always0537.github.io/alweice-hub/install.sh | sh -s -- --with-web
   ```

2. Open a **new** terminal and choose a password for the web page:

   ```sh
   alweice-hub password set
   ```

3. Open <http://127.0.0.1:7800> in your browser and sign in with that password.

## Start your first conversation

1. Press **Agent settings**. Under **Add an agent**, choose the type, type a name such as `Claude`, and press **Add**. If it says **Not signed in**, press **Sign in** next to it.

   On Linux, if **Detected CLIs** does not show your agent, [do this first](docs/install.md#an-agent-is-not-found).
2. Close the settings and press **New conversation**.
3. Choose the folder of your project and press **Start**.
4. Write what you want done and press `Enter`.

## Use it on your phone

The Hub only listens on its own computer. [Tailscale](https://tailscale.com) gives your phone a private way in:

1. Install Tailscale on the computer and on the phone, and sign in to the same account on both.
2. In the Tailscale admin console, open **DNS** and turn on **HTTPS Certificates**.
3. On the computer, run `tailscale serve --bg 7800`. It prints an address like `https://mypc.example.ts.net`.
4. Tell the Hub about that address:

   ```sh
   alweice-hub config add proxy-origins https://mypc.example.ts.net
   alweice-hub restart
   ```

5. Open the address on your phone and sign in.

Anyone who can reach that address can try passwords, so choose a good one. [Open the Hub from another device](docs/proxy.md) has other ways and what to do when it does not open.

## Add another computer

Open **Settings > Machines**, press **Add machine** and type its SSH address, such as `sam@192.168.1.20`. The Hub installs itself there, and the computer shows up in the same page.

## Update

When a new version is out, **Settings > Machines** shows an **Update** button. In a terminal, run `alweice-hub update`.

## More

- [Install, settings and uninstall](docs/install.md)
- [Updates](docs/update.md)
- [Notifications](docs/notifications.md)
- [Lost a phone or laptop?](docs/devices.md)
- [Security](docs/security.md)
- [Working on the code](AGENTS.md)

`alweice-hub --help` lists every command.

## License

[MIT](LICENSE). The Hub also contains open-source packages with their own licenses. **Settings > This device** links to the lists of them.
