import { afterEach, describe, expect, it } from 'vitest';
import { Apps, evaluate, PORT, until, windows } from './helpers.ts';

const apps = new Apps();
const DEBUG = 9302;

afterEach(async () => {
  await apps.cleanup();
});

const fake = (update: object) =>
  JSON.stringify({
    kind: 'running',
    core: { port: PORT, atLogin: false, version: '0.1.0', api: 1 },
    desktopVersion: '0.1.0',
    minApi: 1,
    maxApi: 1,
    update,
  });

async function line(): Promise<string | undefined> {
  let text: string | undefined;
  await until(async () => {
    if ((await windows(DEBUG)).length === 0) return false;
    text = await evaluate(DEBUG, `(() => { const p = document.querySelector('.update'); const b = p && p.querySelector('button'); return p ? JSON.stringify({ text: p.querySelector('span').textContent, button: b.textContent, disabled: b.disabled }) : ''; })()`);
    return Boolean(text);
  }, 30000);
  return text;
}

describe('the status window shows a newer version', () => {
  for (const [phase, button, disabled] of [
    ['available', 'Update', false],
    ['downloading', 'Downloading…', true],
  ] as const) {
    it(`${phase}: Version … is available and a ${disabled ? 'greyed-out ' : ''}${button} button`, async () => {
      const u = apps.user({ ALWEICE_HUB_FAKE_STATE: fake({ version: '0.3.0', phase }) });
      apps.start(u, ['--port', String(PORT), `--remote-debugging-port=${DEBUG}`, '--remote-allow-origins=*']);
      const text = await line();
      expect(text, 'no update line in the window').toBeTruthy();
      expect(JSON.parse(text!)).toEqual({ text: 'Version 0.3.0 is available', button, disabled });
    });
  }
});
