import { afterEach, describe, expect, it, vi } from 'vitest';
import { serviceManager } from './index.ts';
import { label, parsePlist, plist } from './launchd.ts';
import { parseUnit, unitFile, unitName } from './systemd.ts';
import type { Launch } from './types.ts';
import { parseRunValue, regData, runValue, valueName } from './windows.ts';

const unix: Launch = {
  argv: ['/home/a b/.nvm/versions/node/v24.0.0/bin/node', '/home/a b/lib/node_modules/@alweice0537/alweice-hub/bin/alweice-hub.js'],
  env: { HUB_DATA_DIR: '/tmp/hub 100%' },
  path: '/home/a b/.local/bin:/usr/bin',
};
const win: Launch = {
  argv: ['C:\\Program Files\\nodejs\\node.exe', 'C:\\Users\\a b\\AppData\\Roaming\\npm\\node_modules\\@alweice0537\\alweice-hub\\bin\\alweice-hub.js'],
  env: { HUB_DATA_DIR: 'C:\\Temp\\hub' },
  path: 'C:\\Windows',
};

afterEach(() => vi.unstubAllEnvs());

describe('serviceManager', () => {
  it('picks one per platform', () => {
    expect(serviceManager('win32').name).toBe('logon');
    expect(serviceManager('darwin').name).toBe('launchd');
    expect(serviceManager('linux').name).toBe('systemd');
  });
});

describe('names', () => {
  it('use HUB_SERVICE_NAME when set', () => {
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-x');
    expect(valueName()).toBe('alweice-hub-test-x');
    expect(unitName()).toBe('alweice-hub-test-x.service');
    expect(label()).toBe('com.alweice.alweice-hub-test-x');
  });

  it('use the real names otherwise', () => {
    vi.stubEnv('HUB_SERVICE_NAME', '');
    expect(valueName()).toBe('AlweiceHub');
    expect(unitName()).toBe('alweice-hub.service');
    expect(label()).toBe('com.alweice.hub');
  });
});

describe('Windows Run value', () => {
  it('quotes every argument and starts through a headless console', () => {
    vi.stubEnv('SystemRoot', 'C:\\Windows');
    expect(runValue(win, 7801)).toBe(
      '"C:\\Windows\\System32\\conhost.exe" "--headless" "C:\\Program Files\\nodejs\\node.exe" ' +
        '"C:\\Users\\a b\\AppData\\Roaming\\npm\\node_modules\\@alweice0537\\alweice-hub\\bin\\alweice-hub.js" "start" "--port" "7801"',
    );
    expect(runValue({ ...win, argv: ['C:\\Hub\\Alweice Hub.cmd'] }, 7800)).toBe(
      '"C:\\Windows\\System32\\conhost.exe" "--headless" "C:\\Hub\\Alweice Hub.cmd" "start"',
    );
  });

  it('parses back to the argv', () => {
    expect(parseRunValue(runValue(win, 7801))).toEqual(win.argv);
    expect(parseRunValue(runValue(win, 7800))).toEqual(win.argv);
    expect(parseRunValue(runValue({ ...win, argv: ['C:\\Hub\\Alweice Hub.cmd'] }, 7800))).toEqual(['C:\\Hub\\Alweice Hub.cmd']);
  });

  it('reads the data out of reg query output', () => {
    const data = '"C:\\Windows\\System32\\conhost.exe" "--headless" "C:\\a b\\node.exe" "start"';
    const out = `\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    alweice-hub-test    REG_SZ    ${data}\r\n\r\n`;
    expect(regData(out, 'alweice-hub-test')).toBe(data);
    expect(regData(out, 'AlweiceHub')).toBeNull();
  });
});

describe('systemd unit', () => {
  it('runs the core with its environment, quoting and escaping %', () => {
    expect(unitFile(unix, 7801, '/home/a/.alweice-hub/logs/hub.log')).toBe(
      [
        '[Unit]',
        'Description=Alweice Hub',
        'After=network.target',
        '',
        '[Service]',
        'ExecStart="/home/a b/.nvm/versions/node/v24.0.0/bin/node" "/home/a b/lib/node_modules/@alweice0537/alweice-hub/bin/alweice-hub.js" "run" "--port" "7801"',
        'Environment="HUB_DATA_DIR=/tmp/hub 100%%"',
        'Environment="PATH=/home/a b/.local/bin:/usr/bin"',
        'StandardOutput=append:/home/a/.alweice-hub/logs/hub.log',
        'StandardError=append:/home/a/.alweice-hub/logs/hub.log',
        'Restart=on-failure',
        'RestartSec=3',
        '',
        '[Install]',
        'WantedBy=default.target',
        '',
      ].join('\n'),
    );
  });

  it('leaves out --port for the default port and env when empty', () => {
    const text = unitFile({ ...unix, env: {} }, 7800, '/l');
    expect(text).toContain('alweice-hub.js" "run"\n');
    expect(text).not.toContain('HUB_DATA_DIR');
  });

  it('parses back to the argv', () => {
    expect(parseUnit(unitFile(unix, 7801, '/l'))).toEqual(unix.argv);
    expect(parseUnit(unitFile(unix, 7800, '/l'))).toEqual(unix.argv);
    const odd = { ...unix, argv: ['/a "q"/50%/b\\c'] };
    expect(parseUnit(unitFile(odd, 7800, '/l'))).toEqual(odd.argv);
  });
});

describe('launchd plist', () => {
  it('lists each argument and the environment, escaping XML', () => {
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test');
    expect(plist({ ...unix, path: '/a&b' }, 7801, '/Users/a/hub.log')).toBe(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.alweice.alweice-hub-test</string>
  <key>ProgramArguments</key>
  <array>
    <string>/home/a b/.nvm/versions/node/v24.0.0/bin/node</string>
    <string>/home/a b/lib/node_modules/@alweice0537/alweice-hub/bin/alweice-hub.js</string>
    <string>run</string>
    <string>--port</string>
    <string>7801</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HUB_DATA_DIR</key>
    <string>/tmp/hub 100%</string>
    <key>PATH</key>
    <string>/a&amp;b</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>/Users/a/hub.log</string>
  <key>StandardErrorPath</key>
  <string>/Users/a/hub.log</string>
</dict>
</plist>
`);
  });

  it('parses back to the argv', () => {
    expect(parsePlist(plist(unix, 7801, '/l'))).toEqual(unix.argv);
    expect(parsePlist(plist(unix, 7800, '/l'))).toEqual(unix.argv);
    const odd = { ...unix, argv: ['/a<b>&c/node'] };
    expect(parsePlist(plist(odd, 7800, '/l'))).toEqual(odd.argv);
  });
});
