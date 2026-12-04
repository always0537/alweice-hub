// Checks whether another machine has the Hub; a Linux or macOS machine installs or updates itself from the GitHub release.
// The scripts below are fixed text; the only values put into them are this Hub's version, a package name
// from a fixed list and the release address, all checked against a safe pattern first.
import { UserError } from '../errors.ts';
import { VERSION } from '../version.ts';
import { sshError, sshRun, type SshResult, type SshTarget } from './ssh.ts';
import type { MachineOs, RemoteStatus } from '../../src/types.ts';

export type Target = 'win-x64' | 'linux-x64' | 'linux-arm64' | 'darwin-x64' | 'darwin-arm64';
export type Remote = SshTarget & { os: MachineOs };

const REPO = 'https://github.com/always0537/alweice-agent-hub';
const OS_NAME: Record<MachineOs, string> = { linux: 'Linux', darwin: 'Darwin', windows: 'Windows' };
const SAFE = /^[A-Za-z0-9.:/_~+-]+$/;

/** Exit codes the install scripts use for a failed download */
const OFFLINE = 3;
const MISSING = 4;

const UNIX_HUB = '"$HOME/.local/share/alweice-hub/bin/alweice-hub"';

const UNIX_PROBE = `
printf 'os=%s\\n' "$(uname -s)"
printf 'arch=%s\\n' "$(uname -m)"
h=${UNIX_HUB}
if [ -x "$h" ]; then printf 'status=%s\\n' "$("$h" status --json 2>/dev/null)"; fi
`;

const UNIX_INSTALL = `
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --connect-timeout 15 --retry 2 -o "$tmp/$1" "$base/$1" || { c=$?; [ $c -eq 22 ] && exit ${MISSING}; exit ${OFFLINE}; }
  elif command -v wget >/dev/null 2>&1; then
    wget -q -T 15 -t 3 -O "$tmp/$1" "$base/$1" || { c=$?; [ $c -eq 8 ] && exit ${MISSING}; exit ${OFFLINE}; }
  else
    echo 'Neither curl nor wget is installed.' >&2
    exit ${OFFLINE}
  fi
}
fetch SHA256SUMS
fetch "$file"
want=$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
if command -v sha256sum >/dev/null 2>&1; then got=$(sha256sum "$tmp/$file" | cut -d' ' -f1); else got=$(shasum -a 256 "$tmp/$file" | cut -d' ' -f1); fi
if [ -z "$want" ] || [ "$want" != "$got" ]; then echo "The download of $file does not match its checksum." >&2; exit 1; fi
tar xzf "$tmp/$file" -C "$tmp"
# The service gets the PATH the user's login shell sets up, not ssh's minimal one, so agents are found
p=$("\${SHELL:-/bin/sh}" -lic 'printf "\\n@@PATH@@%s\\n" "$PATH"' 2>/dev/null </dev/null | sed -n 's/^@@PATH@@//p' | tail -n 1) || p=
case $p in *' '*) p= ;; esac
if [ -n "$p" ]; then PATH=$p; export PATH; fi
"$tmp/alweice-hub/install.sh"
`;

const UNIX_START = `${UNIX_HUB} start\n`;

const WIN_HUB = "(Join-Path $env:LOCALAPPDATA 'Programs\\AlweiceHub\\bin\\alweice-hub.cmd')";

const WIN_PROBE = `
'os=' + $(if ($env:OS -eq 'Windows_NT') { 'Windows' } else { $env:OS })
'arch=' + $env:PROCESSOR_ARCHITECTURE
$h = ${WIN_HUB}
if (Test-Path $h) { 'status=' + ((& $h status --json 2>$null) -join '') }
exit 0
`;

const WIN_START = `
& ${WIN_HUB} start
exit $LASTEXITCODE
`;

/** Runs a whole PowerShell script as one block */
export function powershell(script: string): string {
  return `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand ${Buffer.from(script, 'utf16le').toString('base64')}`;
}

/** Machine and architecture as uname or Windows report them */
export function targetOf(os: string, arch: string): Target | null {
  const a = arch.toLowerCase();
  const x64 = a === 'x86_64' || a === 'amd64';
  const arm64 = a === 'aarch64' || a === 'arm64';
  if (os === 'Linux') return x64 ? 'linux-x64' : arm64 ? 'linux-arm64' : null;
  if (os === 'Darwin') return x64 ? 'darwin-x64' : arm64 ? 'darwin-arm64' : null;
  if (os === 'Windows') return x64 ? 'win-x64' : null;
  return null;
}

type Probed = Omit<RemoteStatus, 'currentVersion' | 'release'>;

/** key=value lines from the probe scripts */
export function parseProbe(stdout: string): Probed | null {
  const kv = new Map<string, string>();
  for (const line of stdout.split(/\r?\n/)) {
    const i = line.indexOf('=');
    if (i > 0) kv.set(line.slice(0, i).trim(), line.slice(i + 1).trim());
  }
  const os = kv.get('os');
  const arch = kv.get('arch');
  if (!os || !arch) return null;
  let status: { version?: unknown; state?: unknown; autostart?: unknown; linger?: unknown } | null = null;
  try {
    status = kv.get('status') ? JSON.parse(kv.get('status')!) : null;
  } catch {
    status = null;
  }
  return {
    os,
    arch,
    target: targetOf(os, arch),
    installed: kv.has('status'),
    version: typeof status?.version === 'string' ? status.version : null,
    running: status?.state === 'running',
    autostart: typeof status?.autostart === 'boolean' ? status.autostart : null,
    linger: typeof status?.linger === 'boolean' ? status.linger : null,
  };
}

/** Checks the probe reply against the operating system chosen for the machine */
export function readProbe(os: MachineOs, r: SshResult): Probed {
  if (r.code !== 0) throw sshError(r);
  const status = parseProbe(r.stdout);
  if (!status) throw new UserError(502, 'error.remoteBadReply');
  if (status.os !== OS_NAME[os]) throw new UserError(400, 'error.wrongOs', { os: OS_NAME[os], actual: status.os });
  return status;
}

/** Where this version's packages are published; HUB_RELEASE_URL replaces the address for tests */
export function release(target: Target, env = process.env.HUB_RELEASE_URL) {
  const file = `alweice-hub-${VERSION}-${target}.${target === 'win-x64' ? 'exe' : 'tar.gz'}`;
  const base = env ? `${env.replace(/\/+$/, '')}/v${VERSION}` : `${REPO}/releases/download/v${VERSION}`;
  const page = env ? base : `${REPO}/releases/tag/v${VERSION}`;
  if (!SAFE.test(base) || !SAFE.test(file)) throw new Error(`Unusable release address ${base}`);
  return { base, file, page };
}

async function probe(r: Remote): Promise<Probed> {
  const res = r.os === 'windows' ? await sshRun(r, powershell(WIN_PROBE)) : await sshRun(r, 'sh -s', UNIX_PROBE);
  return readProbe(r.os, res);
}

export async function remoteStatus(r: Remote): Promise<RemoteStatus> {
  const status = await probe(r);
  const rel = status.target ? release(status.target as Target) : null;
  return { ...status, currentVersion: VERSION, release: rel && { page: rel.page, file: rel.file } };
}

function failure(r: SshResult, key: string): UserError {
  if (r.timedOut || r.code === 255) return sshError(r);
  return new UserError(502, key, { detail: (r.stderr || r.stdout).trim().split(/\r?\n/).slice(-6).join('\n') });
}

/** The install script with the release it downloads from; release() has already checked both values */
export function installScript(rel: { base: string; file: string }): string {
  return `base='${rel.base}'\nfile='${rel.file}'\n${UNIX_INSTALL}`;
}

/** Has a Linux or macOS machine download this Hub's version from the release and install it */
export async function installRemote(r: Remote): Promise<RemoteStatus> {
  if (r.os === 'windows') throw new UserError(409, 'error.windowsManualInstall');
  const status = await probe(r);
  if (!status.target) throw new UserError(400, 'error.unsupportedPlatform', { platform: `${status.os} ${status.arch}` });
  const rel = release(status.target as Target);
  const res = await sshRun(r, 'sh -s', installScript(rel), 900000);
  const params = { version: VERSION, file: rel.file, page: rel.page };
  if (res.code === OFFLINE) throw new UserError(502, 'error.remoteOffline', params);
  if (res.code === MISSING) throw new UserError(502, 'error.releaseMissing', params);
  if (res.code !== 0) throw failure(res, 'error.remoteInstallFailed');
  return remoteStatus(r);
}

export async function startRemote(r: Remote): Promise<RemoteStatus> {
  const status = await probe(r);
  if (!status.installed) throw new UserError(409, 'error.remoteNotInstalled');
  const res = r.os === 'windows' ? await sshRun(r, powershell(WIN_START)) : await sshRun(r, 'sh -s', UNIX_START);
  if (res.code !== 0) throw failure(res, 'error.remoteStartFailed');
  return remoteStatus(r);
}
