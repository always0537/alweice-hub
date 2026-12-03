import { describe, expect, it } from 'vitest';
import { serviceManager } from './index.ts';
import { plist } from './launchd.ts';
import { unitFile } from './systemd.ts';
import type { Launch } from './types.ts';
import { logonCommand } from './windows.ts';

const unix: Launch = { node: '/home/a b/hub/runtime/bin/node', cli: '/home/a b/hub/app/server/cli.ts', args: [], path: '/home/a b/.local/bin:/usr/bin' };

describe('serviceManager', () => {
  it('picks one per platform', () => {
    expect(serviceManager('win32').name).toBe('logon');
    expect(serviceManager('darwin').name).toBe('launchd');
    expect(serviceManager('linux').name).toBe('systemd');
  });
});

describe('systemd unit', () => {
  it('runs the Hub with the user PATH and quotes paths with spaces', () => {
    const text = unitFile({ ...unix, args: ['--port', '7801'], path: '/x:100%' }, '/home/a/.alweice-agent-hub/logs/hub.log');
    expect(text).toContain('ExecStart="/home/a b/hub/runtime/bin/node" "/home/a b/hub/app/server/cli.ts" "run" "--port" "7801"');
    expect(text).toContain('Environment="PATH=/x:100%%"');
    expect(text).toContain('StandardOutput=append:/home/a/.alweice-agent-hub/logs/hub.log');
    expect(text).toContain('WantedBy=default.target');
  });
});

describe('launchd plist', () => {
  it('lists each argument and escapes XML', () => {
    const text = plist({ ...unix, path: '/a&b' }, '/Users/a/hub.log');
    expect(text).toContain('<string>/home/a b/hub/runtime/bin/node</string>\n    <string>/home/a b/hub/app/server/cli.ts</string>\n    <string>run</string>');
    expect(text).toContain('<string>/a&amp;b</string>');
    expect(text).toContain('<key>RunAtLoad</key>\n  <true/>');
  });
});

describe('Windows logon command', () => {
  it('starts the Hub through a headless console', () => {
    const cmd = logonCommand({ node: 'C:\\Hub\\runtime\\node.exe', cli: 'C:\\Hub\\app\\server\\cli.ts', args: [], path: '' });
    expect(cmd).toMatch(/^"[^"]*\\System32\\conhost\.exe" "--headless" "C:\\Hub\\runtime\\node\.exe" "C:\\Hub\\app\\server\\cli\.ts" "start"$/);
  });
});
