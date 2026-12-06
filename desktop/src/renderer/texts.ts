import type { HubState, Kind } from '../hub-state.ts';

// Text between backticks is shown as a command

export const TITLES: Record<Kind, string> = {
  loading: 'Checking the core…',
  running: 'The core is running',
  stopped: 'The core is not running',
  foreign: 'Port {port} is in use',
  startFailed: 'The core keeps stopping',
  incompatible: "This app can't use the running core",
};

const fill = (text: string, values: Record<string, string | number | undefined>): string =>
  text.replace(/\{(\w+)\}/g, (_, k: string) => String(values[k] ?? ''));

const seeLog = (log: string | undefined): string => (log ? `See the log: ${log}` : '');

function values(s: HubState): Record<string, string | number | undefined> {
  return {
    port: s.core.port,
    version: s.core.version,
    api: s.core.api,
    desktopVersion: s.desktopVersion,
    minApi: s.minApi,
    maxApi: s.maxApi,
    log: s.log,
  };
}

export const title = (s: HubState): string => fill(TITLES[s.kind], values(s));

/** The paragraphs under the title */
export function body(s: HubState): string[] {
  const v = values(s);
  switch (s.kind) {
    case 'loading':
      return [];
    case 'running': {
      const lines = [fill('Version {version} (API {api}) · http://127.0.0.1:{port} · Alweice Hub starts at login: ', v) + (s.core.atLogin ? 'yes' : 'no')];
      if (s.core.version !== s.desktopVersion) lines.push(fill('This app is {desktopVersion}.', v));
      return lines;
    }
    case 'stopped':
      return ['Alweice Hub is starting it again.'];
    case 'foreign':
      return [fill('Another program, or another user on this computer, is using port {port}.', v)];
    case 'startFailed':
      return [['Alweice Hub keeps trying to start it.', seeLog(s.log)].filter(Boolean).join(' ')];
    case 'incompatible':
      return [fill('The core is version {version} (API {api}); this app is {desktopVersion} and needs API {minApi}–{maxApi}. Reinstall Alweice Hub.', v)];
  }
}

/** Splits text at backticks: odd-numbered parts are commands */
export const parts = (text: string): { text: string; code: boolean }[] =>
  text
    .split('`')
    .map((t, i) => ({ text: t, code: i % 2 === 1 }))
    .filter((p) => p.text !== '');

export type UpdateLine = { text: string; button: string; disabled: boolean };

/** The line about a newer version, under the body; null without one or while loading */
export function updateLine(s: HubState): UpdateLine | null {
  const u = s.update;
  if (!u || s.kind === 'loading') return null;
  switch (u.phase) {
    case 'available':
      return { text: `Version ${u.version} is available`, button: 'Update', disabled: false };
    case 'downloading':
      return { text: `Version ${u.version} is available`, button: 'Downloading…', disabled: true };
    case 'failed':
      if (u.reason === 'installerRunning') {
        return { text: `Update failed: the last installer is still running; try again later.${u.log ? ` See ${u.log}` : ''}`, button: 'Update', disabled: false };
      }
      return { text: u.log ? `Update failed. See ${u.log}` : 'Update failed.', button: 'Update', disabled: false };
  }
}

/** The drag prototype's labels */
export const DRAG_PROTOTYPE = { copy: 'Copy', move: 'Move' };
