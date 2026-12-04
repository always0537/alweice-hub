import { describe, expect, it } from 'vitest';
import { UserError } from '../errors.ts';
import { addMachine, getMachine, getRemote, listMachines, nextColor, removeMachine, sameTarget } from '../machines.ts';
import { VERSION } from '../version.ts';
import { installRemote, installScript, parseProbe, powershell, readProbe, release, targetOf } from './deploy.ts';
import { parseTarget, sshError } from './ssh.ts';

const key = (fn: () => unknown) => {
  try {
    fn();
  } catch (e) {
    return (e as { msg?: { key: string } }).msg?.key;
  }
};

describe('parseTarget', () => {
  it('accepts user@host, a bare host or alias, and a port', () => {
    expect(parseTarget('me@192.168.1.30')).toEqual({ target: 'me@192.168.1.30', port: null });
    expect(parseTarget(' build-box ', '2222')).toEqual({ target: 'build-box', port: 2222 });
    expect(parseTarget('a.b_c-d', '')).toEqual({ target: 'a.b_c-d', port: null });
  });

  it('refuses anything ssh could read as an option or a shell could interpret', () => {
    for (const bad of ['-oProxyCommand=x', 'me@-oProxyCommand=x', 'a b', 'a;b', 'a$(x)', 'a:22', 'a/b', '', 'me@', '@host', 42]) {
      expect(key(() => parseTarget(bad))).toBe('error.badSshTarget');
    }
    for (const bad of ['0', '70000', 'x', '22.5']) expect(key(() => parseTarget('host', bad))).toBe('error.badSshPort');
  });
});

describe('targetOf', () => {
  it('maps uname and Windows names to a package', () => {
    expect(targetOf('Linux', 'x86_64')).toBe('linux-x64');
    expect(targetOf('Linux', 'aarch64')).toBe('linux-arm64');
    expect(targetOf('Darwin', 'arm64')).toBe('darwin-arm64');
    expect(targetOf('Darwin', 'x86_64')).toBe('darwin-x64');
    expect(targetOf('Windows', 'AMD64')).toBe('win-x64');
    expect(targetOf('Linux', 'armv7l')).toBeNull();
    expect(targetOf('FreeBSD', 'amd64')).toBeNull();
  });
});

describe('parseProbe', () => {
  it('reads a machine without the Hub', () => {
    expect(parseProbe('os=Linux\narch=x86_64\n')).toEqual({
      os: 'Linux',
      arch: 'x86_64',
      target: 'linux-x64',
      installed: false,
      version: null,
      running: false,
      autostart: null,
      linger: null,
    });
  });

  it('reads the status of an installed Hub, with Windows line endings', () => {
    const status = JSON.stringify({ version: '0.1.0', state: 'running', autostart: true, linger: null });
    expect(parseProbe(`os=Windows\r\narch=AMD64\r\nstatus=${status}\r\n`)).toMatchObject({
      target: 'win-x64',
      installed: true,
      version: '0.1.0',
      running: true,
      autostart: true,
    });
  });

  it('treats an installed Hub that cannot run as installed with no version', () => {
    expect(parseProbe('os=Linux\narch=x86_64\nstatus=\n')).toMatchObject({ installed: true, version: null, running: false });
  });

  it('returns null for an unexpected reply', () => {
    expect(parseProbe('Welcome!\n')).toBeNull();
  });
});

const ok = (stdout: string) => ({ code: 0, stdout, stderr: '', timedOut: false });

describe('readProbe', () => {
  it('accepts a reply from the chosen operating system', () => {
    expect(readProbe('linux', ok('os=Linux\narch=x86_64\n')).target).toBe('linux-x64');
    expect(readProbe('windows', ok('os=Windows\r\narch=AMD64\r\n')).target).toBe('win-x64');
  });

  it('refuses a machine that runs something else', () => {
    expect(key(() => readProbe('linux', ok('os=Darwin\narch=arm64\n')))).toBe('error.wrongOs');
    expect(key(() => readProbe('linux', ok('os=MINGW64_NT-10.0-26100\narch=x86_64\n')))).toBe('error.wrongOs');
    expect(key(() => readProbe('windows', { code: 127, stdout: '', stderr: 'sh: powershell: not found', timedOut: false }))).toBe('error.sshFailed');
  });

  it('reports ssh failures as such, not as the wrong system', () => {
    expect(key(() => readProbe('windows', { code: 255, stdout: '', stderr: 'Connection refused', timedOut: false }))).toBe('error.sshUnreachable');
    expect(key(() => readProbe('linux', { code: -1, stdout: '', stderr: '', timedOut: true }))).toBe('error.sshTimeout');
    expect(key(() => readProbe('linux', ok('Welcome!\n')))).toBe('error.remoteBadReply');
  });
});

describe('release', () => {
  it('points at the GitHub release of this version, or at HUB_RELEASE_URL', () => {
    expect(release('linux-x64', undefined)).toEqual({
      base: `https://github.com/always0537/alweice-agent-hub/releases/download/v${VERSION}`,
      file: `alweice-hub-${VERSION}-linux-x64.tar.gz`,
      page: `https://github.com/always0537/alweice-agent-hub/releases/tag/v${VERSION}`,
    });
    expect(release('win-x64', 'http://127.0.0.1:8080/').file).toBe(`alweice-hub-${VERSION}-win-x64.exe`);
    expect(release('win-x64', 'http://127.0.0.1:8080/').base).toBe(`http://127.0.0.1:8080/v${VERSION}`);
  });

  it('puts the release into the install script', () => {
    const script = installScript(release('linux-x64', 'http://127.0.0.1:8080'));
    expect(script.startsWith(`base='http://127.0.0.1:8080/v${VERSION}'\nfile='alweice-hub-${VERSION}-linux-x64.tar.gz'\n`)).toBe(true);
  });

  it('leaves Windows to be installed by hand, without connecting', async () => {
    await expect(installRemote({ target: 'nowhere', port: null, os: 'windows' })).rejects.toMatchObject({ msg: { key: 'error.windowsManualInstall' } });
  });

  it('refuses an address that could break out of the script', () => {
    expect(() => release('linux-x64', "http://x/'; rm -rf ~; '")).toThrow();
  });
});

describe('remote machines', () => {
  const answers = async () => undefined;

  it('adds, lists and removes one once it answers', async () => {
    const m = await addMachine({ target: 'me@10.0.0.9', port: 2222, os: 'linux' }, answers);
    expect(m).toMatchObject({ name: '10.0.0.9', address: '10.0.0.9', ssh: { target: 'me@10.0.0.9', port: 2222, os: 'linux' } });
    expect(listMachines().map((x) => x.id)).toContain(m.id);
    expect(getRemote(m.id).ssh).toEqual({ target: 'me@10.0.0.9', port: 2222, os: 'linux' });
    expect(key(() => getMachine(m.id))).toBe('error.remoteNotConnected');
    await expect(addMachine({ target: 'me@10.0.0.9', port: '2222', os: 'linux' }, answers)).rejects.toMatchObject({ msg: { key: 'error.machineTaken' } });
    removeMachine(m.id);
    expect(listMachines().map((x) => x.id)).not.toContain(m.id);
  });

  it('saves nothing when the machine fails the check or no system is chosen', async () => {
    const before = listMachines().length;
    const refuse = async () => {
      throw new UserError(400, 'error.wrongOs', { os: 'Windows', actual: 'Linux' });
    };
    await expect(addMachine({ target: 'box', os: 'windows' }, refuse)).rejects.toMatchObject({ msg: { key: 'error.wrongOs' } });
    await expect(addMachine({ target: 'box', os: 'beos' }, answers)).rejects.toMatchObject({ msg: { key: 'error.badMachineOs' } });
    expect(listMachines().length).toBe(before);
  });

  it('treats a differently cased host as the same machine, but an unset port only as another unset one', async () => {
    const m = await addMachine({ target: 'me@Box.lan', os: 'linux' }, answers);
    await expect(addMachine({ target: 'me@box.LAN', os: 'linux' }, answers)).rejects.toMatchObject({ msg: { key: 'error.machineTaken' } });
    const port22 = await addMachine({ target: 'me@box.lan', port: 22, os: 'linux' }, answers);
    const otherUser = await addMachine({ target: 'Me@box.lan', os: 'linux' }, answers);
    for (const x of [m, port22, otherUser]) removeMachine(x.id);
    expect(sameTarget({ target: 'a', port: null }, { target: 'a', port: 22 })).toBe(false);
    expect(sameTarget({ target: 'u@A', port: 22 }, { target: 'u@a', port: 22 })).toBe(true);
  });

  it('shortens a long host name used as the default name, but refuses a long name typed in', async () => {
    const host = `${'a'.repeat(60)}.example.com`;
    const m = await addMachine({ target: host, os: 'linux' }, answers);
    expect(m.name).toBe(host.slice(0, 40));
    removeMachine(m.id);
    await expect(addMachine({ target: 'h2', name: 'x'.repeat(41), os: 'linux' }, answers)).rejects.toMatchObject({ msg: { key: 'error.nameTooLong' } });
  });
});

describe('nextColor', () => {
  it('skips colors in use and cycles once all are taken', () => {
    const first = nextColor([]);
    expect(nextColor([first])).not.toBe(first);
    const used: string[] = [];
    for (let i = 0; i < 6; i++) used.push(nextColor(used));
    expect(new Set(used).size).toBe(6);
    expect(nextColor(used)).toBe(used[0]);
  });
});

describe('powershell', () => {
  it('sends the script as one encoded block', () => {
    const script = "'é' ; exit 3\n";
    const cmd = powershell(script);
    expect(cmd).toMatch(/^powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand [A-Za-z0-9+/=]+$/);
    expect(Buffer.from(cmd.split(' ').at(-1)!, 'base64').toString('utf16le')).toBe(script);
  });
});

describe('sshError', () => {
  it('reports a timeout apart from other failures', () => {
    expect(sshError({ code: -1, stdout: '', stderr: '', timedOut: true }).msg.key).toBe('error.sshTimeout');
    expect(sshError({ code: 255, stdout: '', stderr: 'Permission denied (publickey).', timedOut: false }).msg.key).toBe('error.sshAuth');
    expect(sshError({ code: 255, stdout: '', stderr: 'no route', timedOut: false }).msg.key).toBe('error.sshUnreachable');
  });

  it("doesn't call a remote command's own Permission denied a sign-in failure", () => {
    expect(sshError({ code: 1, stdout: '', stderr: 'cp: Permission denied', timedOut: false }).msg.key).toBe('error.sshFailed');
  });
});
