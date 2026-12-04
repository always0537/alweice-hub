import { afterEach, describe, expect, it, vi } from 'vitest';
import { serviceManager } from './index.ts';
import { label, parsePlist, plist, plistPort } from './launchd.ts';
import { parseUnit, unitFile, unitName, unitPort } from './systemd.ts';
import type { Launch } from './types.ts';
import { appCommand, parseRunValue, regExportValue, runValue, runValuePort, valueName, viaConsole } from './windows.ts';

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

  it('starts the desktop app directly with its background flag', () => {
    const app = { ...win, argv: ['C:\\Users\\a b\\AppData\\Local\\Programs\\AlweiceHub\\Alweice Hub.exe', '--background'] };
    expect(runValue(app, 7801)).toBe('"C:\\Users\\a b\\AppData\\Local\\Programs\\AlweiceHub\\Alweice Hub.exe" "--background" "--port" "7801"');
    expect(runValue(app, 7800)).toBe('"C:\\Users\\a b\\AppData\\Local\\Programs\\AlweiceHub\\Alweice Hub.exe" "--background"');
    expect(viaConsole(runValue(app, 7800))).toBe(false);
    expect(viaConsole(runValue(win, 7800))).toBe(true);
    expect(parseRunValue(runValue(app, 7801))).toEqual(app.argv);
    expect(parseRunValue(runValue(app, 7800))).toEqual(app.argv);
    expect(runValuePort(runValue(app, 7801))).toBe(7801);
    expect(runValuePort(runValue(app, 7800))).toBe(7800);
    expect(parseRunValue('"C:\\Users\\a b\\AppData\\Local\\Programs\\AlweiceHub\\Alweice Hub.exe" --background --port 7801')).toEqual(app.argv);
    expect(appCommand(runValue(app, 7801))).toEqual([...app.argv, '--port', '7801']);
    expect(appCommand(runValue(win, 7801))).toBeNull();
    expect(appCommand('"C:\\Hub\\bin\\alweice-hub.cmd" start')).toBeNull();
    expect(appCommand('"C:\\Hub\\other.exe" --port 7801')).toBeNull();
  });

  it('reads the port back, 7800 when there is no --port', () => {
    expect(runValuePort(runValue(win, 7801))).toBe(7801);
    expect(runValuePort(runValue(win, 7800))).toBe(7800);
  });

  it('reads a value out of a reg export, unescaping it', () => {
    const text = [
      'Windows Registry Editor Version 5.00',
      '',
      '[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]',
      '"OneDrive"="\\"C:\\\\Program Files\\\\OneDrive.exe\\" /background"',
      '"alweice-hub-test"="\\"C:\\\\WINDOWS\\\\System32\\\\conhost.exe\\" \\"--headless\\" \\"C:\\\\Users\\\\王小明\\\\node.exe\\" \\"start\\""',
      '"Expanding"=hex(2):25,00,00,00',
      '',
    ].join('\r\n');
    expect(regExportValue(text, 'alweice-hub-test')).toBe('"C:\\WINDOWS\\System32\\conhost.exe" "--headless" "C:\\Users\\王小明\\node.exe" "start"');
    expect(regExportValue(text, 'AlweiceHub')).toBeNull();
  });
});

describe('systemd unit', () => {
  it('runs the core with its environment, quoting and escaping %', () => {
    expect(unitFile(unix, 7801, '/home/a/.alweice-hub/logs/hub.log')).toBe(
      [
        '[Unit]',
        'Description=Alweice Hub',
        'After=network.target',
        'StartLimitIntervalSec=60',
        'StartLimitBurst=5',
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

  it('escapes $ in ExecStart and % in the log path', () => {
    const text = unitFile({ ...unix, argv: ['/opt/$HOME/node'] }, 7800, '/home/100%h/hub.log');
    expect(text).toContain('ExecStart="/opt/$$HOME/node" "run"\n');
    expect(text).toContain('StandardOutput=append:/home/100%%h/hub.log\n');
  });

  it('parses back to the argv and port', () => {
    expect(parseUnit(unitFile(unix, 7801, '/l'))).toEqual(unix.argv);
    expect(parseUnit(unitFile(unix, 7800, '/l'))).toEqual(unix.argv);
    expect(unitPort(unitFile(unix, 7801, '/l'))).toBe(7801);
    expect(unitPort(unitFile(unix, 7800, '/l'))).toBe(7800);
    const odd = { ...unix, argv: ['/a "q"/50%/$x/b\\c'] };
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

  it('parses back to the argv and port', () => {
    expect(parsePlist(plist(unix, 7801, '/l'))).toEqual(unix.argv);
    expect(parsePlist(plist(unix, 7800, '/l'))).toEqual(unix.argv);
    expect(plistPort(plist(unix, 7801, '/l'))).toBe(7801);
    expect(plistPort(plist(unix, 7800, '/l'))).toBe(7800);
    const odd = { ...unix, argv: ['/a<b>&c/node'] };
    expect(parsePlist(plist(odd, 7800, '/l'))).toEqual(odd.argv);
  });
});
