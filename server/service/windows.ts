import { win32 } from 'node:path';
import { run, runOk, type Launch, type ServiceManager } from './types.ts';

const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';
const VALUE = 'AlweiceHub';

/** Runs `alweice-hub start` at logon without a console window; start then launches the Hub in the background */
export function logonCommand(l: Launch): string {
  const conhost = win32.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'conhost.exe');
  return [conhost, '--headless', l.node, l.cli, 'start', ...l.args].map((a) => `"${a}"`).join(' ');
}

export const windows: ServiceManager = {
  name: 'logon',
  available: async () => true,
  async installed() {
    return (await run('reg', ['query', RUN_KEY, '/v', VALUE])).code === 0;
  },
  async install(l) {
    await runOk('reg', ['add', RUN_KEY, '/v', VALUE, '/t', 'REG_SZ', '/d', logonCommand(l), '/f']);
  },
  async uninstall() {
    await run('reg', ['delete', RUN_KEY, '/v', VALUE, '/f']);
  },
  start: () => null,
  stop: () => null,
};
