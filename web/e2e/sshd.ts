// The sshd container the remote-machine spec adds as a machine (PRD-33): the image built from
// `crates/hub-ssh/tests/sshd/Dockerfile` (`HUB_TEST_SSHD_IMAGE`), driven with `docker`. The Rust
// tests drive the same image with `hub_ssh::testing`; Playwright cannot use Rust, so this is the
// TypeScript side of it, for this one spec.
//
// The container gets the Hub this run built (a `test-hooks` build of Linux, so Linux only) as
// `keyuser`'s own, with the same test switches as the e2e cores: a fake home, a PATH holding only
// a fake `claude`, and empty session and quota scripts, all under `/home/keyuser/e2e`. `install`
// starts the remote core from `docker exec`, which has none of those switches, so it is stopped at
// once: the local core starts it again over SSH when it connects, and an SSH session gets the
// switches from `/etc/environment` (sshd's PAM reads it).
import { execFileSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { connect } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const IMAGE = process.env.HUB_TEST_SSHD_IMAGE ?? ''

/** Why the container cannot be used here; `null` when it can. */
export function containerUnavailable(): string | null {
  if (IMAGE === '') return 'HUB_TEST_SSHD_IMAGE is not set'
  if (process.platform !== 'linux') return 'the container runs the Linux Hub this run built'
  return null
}

/** Where the remote core's test files are, in the container. */
export const REMOTE_E2E = '/home/keyuser/e2e'
export const REMOTE_SCRIPT = `${REMOTE_E2E}/session-script.json`
export const REMOTE_WORK = `${REMOTE_E2E}/work`
const REMOTE_HUB = '/home/keyuser/.alweice-hub/bin/alweice-hub'

/** The `alweice-hub` this run built: `HUB_TEST_SSHD_EXE`, else `<target>/debug/alweice-hub`. */
function hubExe(): string {
  const given = process.env.HUB_TEST_SSHD_EXE
  if (given) return given
  // Playwright runs in `web/`; CARGO_TARGET_DIR is relative to the repo root, as cargo reads it.
  const root = resolve('..')
  const target = process.env.CARGO_TARGET_DIR ? resolve(root, process.env.CARGO_TARGET_DIR) : join(root, 'target')
  return join(target, 'debug', 'alweice-hub')
}

function docker(args: string[], input?: string): string {
  return execFileSync('docker', args, { encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'pipe'] })
}

/** Waits until the port answers with sshd's banner. */
async function waitForBanner(port: number, withinMs: number) {
  const until = Date.now() + withinMs
  for (;;) {
    const banner = await new Promise<boolean>((done) => {
      const socket = connect({ host: '127.0.0.1', port })
      socket.setTimeout(2000)
      socket.once('data', (d) => {
        socket.destroy()
        done(String(d).startsWith('SSH-'))
      })
      socket.once('error', () => done(false))
      socket.once('timeout', () => {
        socket.destroy()
        done(false)
      })
    })
    if (banner) return
    if (Date.now() > until) throw new Error(`sshd on port ${port} did not answer`)
    await new Promise((r) => setTimeout(r, 300))
  }
}

/**
 * What a file of `/sys` or `/proc` holds; `null` when it is not there. Another worker's container
 * may go, and its interface with it, at any time.
 */
function kernelValue(path: string): string | null {
  try {
    return readFileSync(path, 'utf8').trim()
  } catch {
    return null
  }
}

/**
 * Whether the interface `name` of this machine has announced its IPv6 link-local address. The
 * kernel adds the address as tentative (flag 0x40) and announces it once it knows that no other
 * machine has it. An interface without IPv6 announces nothing.
 */
function addressAnnounced(name: string): boolean {
  if (kernelValue(`/proc/sys/net/ipv6/conf/${name}/disable_ipv6`) !== '0') return true
  // Each line: address, interface index, prefix length, scope, flags (all hex), interface name.
  const flags = (kernelValue('/proc/net/if_inet6') ?? '')
    .split('\n')
    .map((line) => line.trim().split(/\s+/))
    .filter((fields) => fields[5] === name)
    .map((fields) => parseInt(fields[4], 16))
  return flags.length > 0 && flags.every((f) => (f & 0x40) === 0)
}

/**
 * Waits until the interface `docker run` made on this machine for container `id`, and the bridge
 * it is on, have announced their addresses, a second or two after the container started. Chromium
 * takes the announcement as a change of network and fails the connections it is making right then
 * with ERR_NETWORK_CHANGED: a page loading at that moment does not open, or has no stylesheet.
 */
async function waitForNetwork(id: string, withinMs: number) {
  const index = docker(['exec', id, 'cat', '/sys/class/net/eth0/iflink']).trim()
  const net = '/sys/class/net'
  const veth = readdirSync(net).find((name) => kernelValue(`${net}/${name}/ifindex`) === index)
  if (veth === undefined) throw new Error(`no interface ${index} on this machine for container ${id}`)
  const bridge = readdirSync(net).find((name) => existsSync(`${net}/${name}/brif/${veth}`))
  const names = bridge === undefined ? [veth] : [veth, bridge]
  const until = Date.now() + withinMs
  while (!names.every(addressAnnounced)) {
    if (Date.now() > until) throw new Error(`${names.join(', ')}: no IPv6 address announced`)
    await new Promise((r) => setTimeout(r, 50))
  }
}

export class Sshd {
  private constructor(
    readonly id: string,
    readonly port: number,
    private readonly keyDir: string,
  ) {}

  /** `keyuser@127.0.0.1:<port>`: the target the local core adds. */
  get target(): string {
    return `keyuser@127.0.0.1:${this.port}`
  }

  /**
   * Starts a container with the Hub installed for `keyuser` (stopped), and gives the local core
   * whose data folder is `dataDir` the key `keyuser` accepts as its own. The change the
   * container makes to this machine's network is over when this returns, so pages can be loaded.
   */
  static async start(dataDir: string): Promise<Sshd> {
    const keyDir = mkdtempSync(join(tmpdir(), 'alweice-e2e-ssh-'))
    const key = join(keyDir, 'client')
    execFileSync('ssh-keygen', ['-q', '-t', 'ed25519', '-N', '', '-C', 'hub-e2e', '-f', key])
    const id = docker([
      'run',
      '-d',
      '--rm',
      '-p',
      '127.0.0.1::22',
      '--add-host',
      'host.docker.internal:host-gateway',
      IMAGE,
    ]).trim()
    let sshd: Sshd | null = null
    try {
      // Before the rest, which takes about a second: the browser, which hears of the change a moment
      // after the kernel makes it, is then done with it before the caller loads a page.
      await waitForNetwork(id, 30_000)
      const mapping = docker(['port', id, '22/tcp'])
      const port = mapping
        .split('\n')
        .map((line) => Number(line.trim().split(':').pop()))
        .find((p) => Number.isInteger(p) && p > 0)
      if (port === undefined) throw new Error(`no port for 22 in ${JSON.stringify(mapping)}`)
      sshd = new Sshd(id, port, keyDir)
      sshd.prepare(readFileSync(`${key}.pub`, 'utf8').trim())
      giveKey(dataDir, readFileSync(key), readFileSync(`${key}.pub`))
      await waitForBanner(port, 30_000)
      return sshd
    } catch (e) {
      if (sshd) sshd.remove()
      else docker(['rm', '-f', id])
      throw e
    }
  }

  /** `sh -c <script> sh <args…>` as root in the container. */
  rootSh(script: string, ...args: string[]): string {
    return docker(['exec', this.id, 'sh', '-c', script, 'sh', ...args])
  }

  /** `sh -c <script>` as `keyuser` in the container, with `input` on its stdin. */
  userSh(script: string, input?: string): string {
    const args = ['exec', ...(input === undefined ? [] : ['-i']), '-u', 'keyuser', this.id]
    return docker([...args, 'sh', '-c', script], input)
  }

  /** Rewrites the remote core's session script (it reads it again on every call). */
  writeScript(script: Record<string, unknown>) {
    this.userSh(`cat > ${REMOTE_SCRIPT}`, JSON.stringify(script))
  }

  /** The remote core's own `GET <path>`, asked in the container with its token. */
  remoteGet(path: string): unknown {
    const out = this.userSh(
      'port=$(sed -n \'s/.*"port": *\\([0-9]*\\).*/\\1/p\' ~/.alweice-hub/core.json); ' +
        `curl -fsS -H "Authorization: Bearer $(cat ~/.alweice-hub/token)" "http://127.0.0.1:$port${path}"`,
    )
    return JSON.parse(out)
  }

  /** What to look at when the spec fails: sshd's log and the remote core's log. */
  diagnostics(): string {
    const run = (f: () => string) => {
      try {
        return f()
      } catch (e) {
        return String(e)
      }
    }
    return [
      '--- sshd',
      run(() => execFileSync('docker', ['logs', this.id], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).slice(-8000)),
      '--- remote core.log',
      run(() => this.userSh('tail -n 100 ~/.alweice-hub/logs/core.log 2>&1; cat /etc/environment; ls -la ~/.alweice-hub')),
    ].join('\n')
  }

  remove() {
    try {
      docker(['rm', '-f', this.id])
    } finally {
      rmSync(this.keyDir, { recursive: true, force: true })
    }
  }

  /** `keyuser` accepts `publicKey`; the test switches; the fake machine; the Hub, stopped. */
  private prepare(publicKey: string) {
    this.rootSh(
      'set -e; h=/home/keyuser; mkdir -p "$h/.ssh"; printf \'%s\\n\' "$1" > "$h/.ssh/authorized_keys"; ' +
        'chmod 700 "$h/.ssh"; chmod 600 "$h/.ssh/authorized_keys"; chown -R keyuser:keyuser "$h/.ssh"',
      publicKey,
    )
    // HUB_DATA_DIR too, as the e2e cores have it: HUB_TEST_HOME also moves the default data folder
    // (`~/.alweice-hub`), and the core started over SSH must be the one installed.
    const env = [
      'HUB_DATA_DIR="/home/keyuser/.alweice-hub"',
      `HUB_TEST_HOME="${REMOTE_E2E}/home"`,
      `HUB_TEST_PATH="${REMOTE_E2E}/bin"`,
      `HUB_TEST_SESSION_SCRIPT="${REMOTE_SCRIPT}"`,
      `HUB_TEST_QUOTA_SCRIPT="${REMOTE_E2E}/quota-script.json"`,
    ]
    this.rootSh('printf \'%s\\n\' "$@" >> /etc/environment', ...env)
    // As `fake_machine` in xtask/src/e2e.rs makes it for the local cores.
    this.userSh(
      `set -e; e=${REMOTE_E2E}; mkdir -p "$e/home/.claude" "$e/home/.claude-e2e" "$e/bin" "$e/work"; ` +
        `echo '{}' > "$e/home/.claude-e2e/.credentials.json"; echo '{}' > "$e/session-script.json"; ` +
        `echo '{}' > "$e/quota-script.json"; ` +
        `printf '#!/bin/sh\\necho %s\\n' "'9.9.9 (Claude Code)'" > "$e/bin/claude"; chmod +x "$e/bin/claude"`,
    )
    docker(['cp', hubExe(), `${this.id}:/tmp/alweice-hub`])
    this.rootSh('chown keyuser /tmp/alweice-hub && chmod 755 /tmp/alweice-hub')
    this.userSh('cd ~ && /tmp/alweice-hub install')
    this.userSh(`${REMOTE_HUB} stop`)
  }
}

/** Makes `private`/`public` the SSH key of the core whose data folder is `dataDir`. */
function giveKey(dataDir: string, privateKey: Buffer, publicKey: Buffer) {
  const dir = join(dataDir, 'ssh')
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  // ssh refuses a key others can read.
  writeFileSync(join(dir, 'id_ed25519'), privateKey, { mode: 0o600 })
  // `mode` only counts for a new file; the core may have made its own key already.
  chmodSync(join(dir, 'id_ed25519'), 0o600)
  writeFileSync(join(dir, 'id_ed25519.pub'), publicKey)
}
