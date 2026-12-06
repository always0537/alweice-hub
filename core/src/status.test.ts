import { describe, expect, it } from 'vitest';
import { formatStatus, type StatusJson } from './status.ts';

const self = ['/usr/bin/node', '/lib/alweice-hub/bin/alweice-hub.js'];
const base: StatusJson = {
  version: '0.1.0',
  api: 1,
  port: 7800,
  state: 'running',
  runningVersion: '0.1.0',
  runningApi: 1,
  pid: 12345,
  manager: 'systemd',
  autostart: true,
  linger: true,
  launcher: self,
  dataDir: '/home/me/.alweice-hub',
  log: '/home/me/.alweice-hub/logs/hub.log',
};

describe('formatStatus', () => {
  it('shows a running core that starts at login', () => {
    expect(formatStatus(base, self)).toBe(
      [
        'Alweice Hub 0.1.0',
        'Running:   yes, pid 12345, http://127.0.0.1:7800',
        'At login:  yes (systemd)',
        'Data:      /home/me/.alweice-hub',
        'Log:       /home/me/.alweice-hub/logs/hub.log',
      ].join('\n'),
    );
  });

  it('points out an older running version when the login item is this copy', () => {
    const text = formatStatus({ ...base, runningVersion: '0.0.1' }, self);
    expect(text).toContain('Running 0.0.1; run alweice-hub restart to use 0.1.0');
    expect(formatStatus({ ...base, runningVersion: '0.0.1', launcher: ['/other/node', '/x.js'] }, self)).not.toContain('Running 0.0.1');
  });

  it('shows stopped, foreign, no login item, unavailable and no linger', () => {
    const { runningVersion: _v, runningApi: _a, pid: _p, ...rest } = base;
    expect(formatStatus({ ...rest, state: 'stopped', autostart: false, launcher: null, linger: null }, self)).toContain('Running:   no\nAt login:  no\n');
    expect(formatStatus({ ...rest, state: 'foreign' }, self)).toContain('Running:   no, port 7800 is used by another program');
    expect(formatStatus({ ...rest, state: 'stopped', autostart: null, launcher: null, linger: null }, self)).toContain('At login:  unavailable (no systemd)');
    expect(formatStatus({ ...base, linger: false }, self)).toContain(
      'At login:  yes (systemd)\n           Stops when you log out. To keep it running: loginctl enable-linger\n',
    );
  });
});

describe('formatStatus with the last update check', () => {
  const update = 'Update:    0.3.0 is available. Run npm i -g @alweice0537/alweice-hub@latest, then alweice-hub restart';

  it('adds the update line after Running when npm has a newer version', () => {
    expect(formatStatus(base, self, '0.3.0')).toBe(
      [
        'Alweice Hub 0.1.0',
        'Running:   yes, pid 12345, http://127.0.0.1:7800',
        update,
        'At login:  yes (systemd)',
        'Data:      /home/me/.alweice-hub',
        'Log:       /home/me/.alweice-hub/logs/hub.log',
      ].join('\n'),
    );
    const { runningVersion: _v, runningApi: _a, pid: _p, ...rest } = base;
    expect(formatStatus({ ...rest, state: 'stopped' }, self, '0.3.0')).toContain(`Running:   no\n${update}\nAt login:`);
  });

  it.each([['0.1.0'], ['0.0.9'], [null], ['garbage']])('leaves it out for %j', (latest) => {
    const text = formatStatus(base, self, latest);
    expect(text).not.toContain('Update:');
    expect(text).toBe(formatStatus(base, self));
  });

  it('keeps the restart hint, then the update line', () => {
    expect(formatStatus({ ...base, runningVersion: '0.0.1' }, self, '0.3.0')).toContain(
      `Running:   yes, pid 12345, http://127.0.0.1:7800\n           Running 0.0.1; run alweice-hub restart to use 0.1.0\n${update}\nAt login:`,
    );
  });
});
