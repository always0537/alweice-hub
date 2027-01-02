# Working in this repo

Alweice Hub: a core (`alweice-hub serve`) with an HTTP API, a Vue web app it serves, and a CLI.

## Layout

| Path | What |
| :--- | :--- |
| `crates/hub-core` | Puts the parts together into one HTTP server and one `hub.db`, and hands each what it needs of the others; starting (`core.json`, the data folder lock), unlocking with a passkey, the web files; the tests that need more than one part |
| `crates/hub-base` | What every part of the core uses: errors, clock, ids, settings, log, the database connection, opening `hub.db` and its numbered migrations (`migrations/`), sign-in, lock, the request checks and `layers`, the event bus, the path rules; its `testing` feature has `PartCore`, which serves one part for its integration tests, and a read-only `/api/events` of the part's bus; a change here runs every test |
| `crates/hub-live` | The live, interactive pieces that some parts share but not every part uses: the agents' tools and calling them (`tool`), who calls and who owns a session or terminal (`caller`), doing a repeated request once (`once`), what is still working (`still_working`), watching whether a sign-in ends or locks (`sign_in_watch`), closing a WebSocket with a code (`socket`), writing a text into an address (`address`); its `testing` feature has `asker` |
| `crates/hub-files` | The file routes (`/api/files/*`, `/api/dirs`): reading and changing this machine's files, the trash, uploads, previews, the file side of transfers; previews of another machine's files go through `RemoteFiles`, which the core hands in |
| `crates/hub-folders` | The working folders of sessions and terminals: what kind of folder, its git state, kept in `hub.db`; the git routes (`/api/git/*`): what changed in such a folder |
| `crates/hub-agents` | The agent routes (`/api/agents`, `/api/agent-kinds`): adding, renaming, removing agents, the default agent, the account e-mail; what removing or adding an agent means to the other parts, the core hands in (`AgentChanges`) |
| `crates/hub-plugins` | The plugins: marketplaces, installing, switching, moving into the Hub, the plugins of projects, packing plugins into the store; what it asks of the sessions, the core hands in (`SessionPlaces`) |
| `crates/hub-sessions` | The sessions and what goes with them: the session list and its agents' CLIs, quotas, the agents' MCP endpoint (`/mcp`), attachments, pictures, prompts, variables, sign-ins to the agents' accounts; which project plugins a launch gets, the core hands in (`LaunchPlugins`) |
| `crates/hub-services` | The outside services whose tools the Hub gives its agents (`/api/services`): the accounts of each service, signing in to them and out, keeping and renewing the sign-ins, the MCP client that reads the tools and calls them, the user's setting for each tool, the agents and projects an account is on or off for, and what becomes of each call; asking a service's own API with the sign-in (`Services::send`); its `testing` feature has `FakeService`, a service to test with |
| `crates/hub-pulls` | The pull requests on the git hosts that have to do with the user (`/api/pulls`): the list, kept in memory, and when it is read again; each host is a `GitHost` in `src/hosts/`; what it asks them with the user's sign-in, the core hands in (`ServiceCalls`); its `testing` feature has `FakeCalls` |
| `crates/hub-machines` | The other machines and what talks to them: adding and connecting machines over SSH, forwarding requests, the event sockets and relays, launches, the messages between Hubs and their mail endpoint, the services' tools for sessions on other machines, Web Push, updates of this Hub and the others, the device list; its `testing` feature has the sshd rig |
| `crates/hub-transfers` | The file transfers between machines (`/api/transfers`): the queue, the engine, both ends, their pushes |
| `crates/hub-teams` | The teams of sessions, a lead and the workers it opened: how each session is doing now, acting on a session of this machine or another alike, what a team still needs, and which sessions each one sees; the tools a lead has for its workers, the messages in a team, and the reports to the lead; the sessions of this machine, the core hands in (`TeamSessions`) |
| `crates/hub-schedules` | The schedules (`/api/schedules`): what an agent is to do and when, kept in `hub.db`; when each comes next, and what became of its last run; the tools agents make and change them with; running the script of a schedule (`scripts`); starting what is due (`runs`), and what the sessions it opened say of how it ended (`report`); checking a folder of this machine and the variables of an agent, the core hands in (`FoldersHere`, `AgentVariables`) |
| `crates/hub-terminals` | The terminals (`/api/terminals`): starting shells, the list, what runs in them, ending them; following what each one shows (`screen`); the socket each open one is seen and typed in through |
| `crates/hub-platform` | Everything that differs between operating systems |
| `crates/hub-agent` | The front of the agent crates: the list of agent kinds (`src/adapters/mod.rs`); exports what other crates use of `hub-agent-base` |
| `crates/hub-agent-base` | What every agent kind shares: the `AgentKind` trait, folder and name rules, status, sessions, quotas, sign-in, installing and switching plugins, the agents registry and scan, which take the kinds as `Kinds`, and the helpers of the adapters (`src/adapters/`) |
| `crates/hub-agent-claude` | The Claude Code adapter |
| `crates/hub-agent-codex` | The Codex CLI adapter |
| `crates/hub-agent-agy` | The Antigravity CLI adapter |
| `crates/hub-mask` | Masking e-mail addresses, tokens and the like in text that is shown or logged |
| `crates/hub-client` | The CLI's way to the core: `core.json`, the token, the API, connection messages; version numbers, the latest version (`latest.json`), release downloads, `SHA256SUMS` and its signature, the web app archive, the install lock |
| `crates/hub-http` | HTTPS requests to the outside: the TLS setup and the proxy rule, for `hub-client`, `hub-machines`, `hub-services` and `hub-agent-claude` |
| `crates/hub-ssh` | SSH to other machines through the system OpenSSH client, run as child processes: targets, host keys, fixed remote commands, the hub's own key, port forwarding; the sshd container the tests use |
| `crates/hub-cli` | The `alweice-hub` executable |
| `crates/workspace-hack` | No code: its `Cargo.toml`, which `cargo hakari` writes, makes any subset of the crates resolve the same third-party features, so they share one build cache |
| `web/` | Vue 3 web app; builds to `web/dist`, shipped as `alweice-web/` next to the executable |
| `scripts/` | Install script templates (`install.ps1.in`, `install.sh.in`); `cargo xtask render-scripts` fills them |
| `.github/workflows/` | `ci.yml` (every PR check), `release.yml` (a `v*` tag publishes a release; only its `publish` and `pages` jobs may write) |
| `xtask/` | `cargo xtask ci`, `dist`, `e2e`, `smoke-scan`, and the release steps (`render-scripts`, `web-tarball`, `release ...`) |

Run every check with `cargo xtask ci`: fmt and the `check-*` steps run every time, clippy and the tests
only where the changes since the merge-base with `origin/master` (uncommitted ones too) affect them.
`cargo xtask e2e` runs the browser tests, also only when the changes affect them. `--all` (or
`HUB_TEST_ALL=1`) runs every test.
The SSH tests do nothing unless `HUB_TEST_SSHD_IMAGE` names the image of their sshd container:

```
docker build -t alweice-hub-sshd crates/hub-ssh/tests/sshd
HUB_TEST_SSHD_IMAGE=alweice-hub-sshd cargo test -p hub-ssh --features test-hooks --tests
```

The PNG icons in `web/public/icons` are committed. Draw them again only when a mark in `web/src/assets`
or a size changes (in `web/`):

```
npx playwright install chromium
node scripts/make-icons.mjs
```

`cargo xtask changes` prints what runs and why; a part's change runs that part, the parts that use
it, the tests of the core tagged with them, its unit tests and `basic`. The tags are in
`tests/tags.toml` of `hub-core` and `hub-cli`; a change to one of these two crates itself runs all of
its tests, a change to one test file only that file. The unit tests of `hub-cli` also run when a
crate it depends on directly changes.
When only some crates are selected, only those are built, tested and checked by clippy; when none
is, neither runs (except clippy on the release build of `hub-client`).
The PR of a SPEC goes into the branch of its PRD (`prd/<NN>`); one PR then merges the whole PRD into
`master`. CI runs the selection for a PR into `prd/**` and for a small fix straight into `master`: all
of it on Linux, on Windows only its OS-related tests (`HUB_TEST_OS_ONLY`: those of `hub-platform` and
those tagged `runs_the_executable`). The PR of a whole PRD, a `*-runs` branch and a release run every
test on both, so an error that only Windows has shows up there; to check Windows earlier, push
`<branch>-runs`. A release runs no test when such a run already passed for the same content, and a
pull request that changes only the version runs none either (fmt and `check-*` still run); after a
small fix in `master`, push the commit of the new version as `<branch>-runs` before its tag, or the
release runs every test itself. `*-runs` does not match a name with a `/`, so push the branch of a whole PRD under a
name without one, for example `prd66-runs`.
`crates/hub-core/tests/basic.rs` starts the whole server and runs for every change to the product, so
only short flows belong in it. `cargo xtask check-tags` (part of `cargo xtask ci`) fails on a test
file of `hub-core` or `hub-cli` without tags. `cargo xtask check-layers` (part of `cargo xtask ci`)
checks that the crates depend on each other only along the table in `xtask/src/layers.rs`; a new
dependency between parts needs a design change first.
After adding a third-party dependency or changing its features, run `cargo hakari generate` and
`cargo hakari manage-deps`, and update `xtask/release-features.txt` (`cargo xtask
check-release-features` prints the differences; a feature the release build did not have needs a
reason).
`cargo xtask dist` builds `target/release/alweice-hub` with the web app next to it.
`cargo xtask smoke-scan` shows what `agent scan` finds on this machine (real CLIs, `--version` only).

## Licenses of packages

What a release ships brings the licenses of the packages in it, in two lists that are made for you:

- **The executable:** after a change to `Cargo.lock`, to the Rust version or to ported code, run
  `cargo xtask licenses` and commit `crates/hub-cli/THIRD-PARTY-LICENSES.txt`. `cargo xtask
  check-licenses` (part of `cargo xtask ci`) fails when it is out of date. `alweice-hub licenses`
  prints it.
- **The web app:** `npm run build` writes it into `web/dist` (`web/scripts/licenses.mjs`).

Both stop when a package needs a look:

- **Its license is not allowed yet:** read it first. Add it to `ALLOWED` only if it lets us release
  the Hub under the MIT license.
- **Its text is missing:** copy it from the repository of the package into `xtask/licenses/` or
  `web/licenses/`, and name it in `MISSING` or `NOT_INSTALLED`.

Code ported from another project goes into `OTHERS` in `xtask/src/licenses.rs` with its license.

## Where new code goes

- Only one crate uses it: in that crate.
- Almost every crate uses it and it seldom changes: `hub-base`. Every PR that changes
  `hub-base` runs every test, so one that adds something new there says why almost every crate will
  use it.
- Some crates share it, but not all: `hub-live`, or a crate for its subject; not `hub-base`.
- When a second crate needs it, move it to a shared place; do not copy it.

A new crate goes into `members` and `[workspace.dependencies]` of the root `Cargo.toml`, the table in
`xtask/src/layers.rs`, `SCANNED_CRATES` in `xtask/src/platform.rs`, and the layout and rule 2 here. Then
run `cargo hakari generate` and `cargo hakari manage-deps`, and update `xtask/release-features.txt` when
`cargo xtask check-release-features` prints differences. For a part, see also "A part" below.

## Adding a part, an endpoint, a migration, a test across parts

**An endpoint**, for example in the plugins: add the route to `routes()` in
`crates/hub-plugins/src/api.rs`, with a handler that takes `State<PluginsState>`. A path with a body
limit, an upload or a content policy of its own, or one that is only for browsers or not passed on to
other machines, needs a `PathRule` in `hub_plugins::rules()`. Which test it needs, and
where, is in `REVIEW_RULE.md` (測試層級); one in `crates/hub-plugins/tests/` starts the part with
`common::start()`. Nothing changes in `hub-core`.

**A migration**: take the next number of the whole program and put the file in `migrations/` of the
part that owns the table; add it to that part's `MIGRATIONS` and `migrations/README.md`. One that
changes tables of two or more parts, or of `hub-base`, goes in `hub-base`. When two PRs take the same
number, the database no longer opens in the tests of the one merged later: give that one the next
number.

**A part** is a new crate that exports `Deps`, `rules()`, `assemble`, `MIGRATIONS`, `Hooks` and a
`testing` feature, as `crates/hub-plugins/src/lib.rs` does.

1. Give it a row in the table in `xtask/src/layers.rs`; which parts it may use is a design decision.
2. In `hub-core`: call its `assemble` in `server.rs` after the parts it needs, add its `Hooks` to
   `TestHooks`, its `rules()` to `rules.rs`, its `MIGRATIONS` to `all_migrations()`, and its routes and
   background work to `tests/basic.rs`.
3. Add it to `SCANNED_CRATES` in `xtask/src/platform.rs`, and to the layout and rule 2 here.

**A test across parts** goes in `crates/hub-core/tests/` and uses `TestCore`. Add its file to
`crates/hub-core/tests/tags.toml` with `uses`, the parts it uses; when in doubt, name more, as a
missing one means the test does not run when that part changes. If it runs the built `alweice-hub`,
add `runs_the_executable` with the reason, and `hub-cli` to `uses`. A test that needs one part, and
the ones that part may use, goes in that part instead.

## Rules

1. **Never use the default data folder or port.** The user's own Hub may be running
   on this machine with the defaults (`~/.alweice-hub`, port 7800). Tests and manual runs set
   `HUB_DATA_DIR` to a new folder under the system temp folder (`cargo xtask e2e` uses a new
   folder under `<target>/e2e` instead) and use port 7801 or above (tests pick a free port). Never start the core with the defaults, and never touch `~/.alweice-hub`
   or port 7800. Run the executable you built by its full path (`target/debug/alweice-hub`);
   `alweice-hub` on PATH may be the user's own.
2. **OS-specific code lives only in `crates/hub-platform`.** Each difference has three
   implementations: Windows, Linux and a fake for tests. (`xtask` is a build tool, not part of
   the product, and may check the OS itself.) `cargo xtask check-platform` (part of
   `cargo xtask ci`) scans `hub-core`, `hub-base`, `hub-live`, `hub-files`, `hub-folders`, `hub-agents`, `hub-plugins`, `hub-sessions`, `hub-services`, `hub-pulls`, `hub-machines`, `hub-transfers`, `hub-teams`, `hub-schedules`, `hub-terminals`, `hub-agent`, `hub-agent-base`, `hub-agent-claude`,
   `hub-agent-codex`, `hub-agent-agy`, `hub-mask`, `hub-client`, `hub-http`, `hub-ssh` and `hub-cli` for `cfg(windows)`, `std::os::...`, OS crates and the like, and fails on any match. What does
   not ship is skipped: unit test files named `tests.rs`, integration tests in
   `crates/<crate>/tests/` (put tests that differ per OS there) and `build.rs` (which reads the
   target from `CARGO_CFG_TARGET_OS`, not `cfg!`). Texts that differ per OS (the linger and
   "no systemd" messages) come from `hub-platform`; the CLI only prints them.
3. **Test-only switches sit behind the `test-hooks` feature.** Their environment variables start
   with `HUB_TEST_`. Release builds do not include them.
4. **Tests do not change their own process's environment variables.** Pass settings as arguments
   or inject them; setting the environment of a child process a test starts is fine.
5. **Write no comments.** When code needs explaining, change the code: a better name, a smaller
   function, a test. Never excuse bad code in a comment. Only these may stay, in English and in one
   line if possible:
   - a limit from outside (the OS, a browser, ssh, an agent's CLI) that the code cannot show and
     someone would break without knowing it;
   - where ported code comes from and how it differs, as `REVIEW_RULE.md` asks;
   - doc comments that are the CLI's `--help` text.

   Reasons for our own choices go in the commit message. Commit messages are in English, with an
   imperative title of at most 72 characters.
6. **Do not use `git add -A` or `git add .`;** name the files. Never push `master`.
7. **Every text the web app shows is in `web/src/texts.ts`.**
8. **Agent kind names (for example `claude`, `agy`) appear only in the adapter crates
   (`crates/hub-agent-claude/`, `crates/hub-agent-codex/`, `crates/hub-agent-agy/`), in
   `crates/hub-agent/src/adapters/` and `crates/hub-agent-base/src/adapters/`, and in tests.** No other code branches on the kind of an agent. `cargo xtask check-kinds` (part of
   `cargo xtask ci`) fails on a string literal equal to a kind name elsewhere; Rust unit tests go in
   separate `tests.rs` files, which it skips. In the same way the ids of the git hosts (for example
   `bitbucket`) appear only in `crates/hub-pulls/src/hosts/`, in
   `crates/hub-services/src/service.rs`, in `crates/hub-plugins/src/market.rs` (a word of the
   marketplace format) and in tests: what differs between hosts is data in `Pull`.
9. **The CLI talks to the core only through its API (`hub-client`), with four exceptions**, all
   for things that must work while the core is not running: `alweice-hub password set` opens the
   database (`password.rs`); `alweice-hub config` reads and writes `config.json` (`config.rs`,
   with `hub_core::config` only); `install` and `uninstall` change the data folder themselves
   (`install.rs`, `uninstall.rs`, with `hub_core::config` only); `alweice-hub apart` writes why a
   restart failed to `logs/core.log` (`terminal.rs`, with `hub_base::log` only). `serve.rs` is the
   core itself.
   `cargo xtask check-cli-core` checks, file by file, that nothing else in `crates/hub-cli/src`
   uses `hub_core`.
