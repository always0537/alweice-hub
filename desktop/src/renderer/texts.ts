import type { HubState, Kind, Notice } from '../hub-state.ts';

// Text between backticks is shown as a command

export const TITLES: Record<Kind, string> = {
  loading: 'Checking the core…',
  running: 'The core is running',
  stopped: 'The core is not running',
  foreign: 'Port {port} is in use',
  startFailed: 'The core did not start',
  incompatible: "This app can't use the running core",
};

const fill = (text: string, values: Record<string, string | number | undefined>): string =>
  text.replace(/\{(\w+)\}/g, (_, k: string) => String(values[k] ?? ''));

const seeLog = (log: string | undefined): string => (log ? `See the log: ${log}` : '');

const atLogin = (a: boolean | null): string => (a === null ? 'unavailable' : a ? 'yes' : 'no');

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
      const lines = [fill('Version {version} (API {api}) · port {port} · starts at login: ', v) + atLogin(s.core.autostart)];
      if (s.core.version !== s.desktopVersion) lines.push(fill('This app is {desktopVersion}.', v));
      return lines;
    }
    case 'stopped':
      return ['Start it with `alweice-hub start`.'];
    case 'foreign':
      return [fill('Another program, or another user on this computer, is using port {port}.', v)];
    case 'startFailed':
      return [seeLog(s.log)].filter(Boolean);
    case 'incompatible':
      return [
        fill(
          'The core is version {version} (API {api}); this app is {desktopVersion} and needs API {minApi}–{maxApi}. ' +
            'Update the core with `npm i -g @alweice0537/alweice-hub@latest` and run `alweice-hub restart`, or update this app.',
          v,
        ),
      ];
  }
}

export function notice(n: Notice, s: HubState): string {
  switch (n) {
    case 'autostartFailed':
      return ['Could not set the core to start at login.', seeLog(s.log)].filter(Boolean).join(' ');
    case 'autostartUnavailable':
      return "This computer has no systemd user instance, so the core won't start at login. It runs until you log out.";
    case 'wrongLocation':
      return "Move Alweice Hub to Applications and open it again. It can't start at login from where it is now.";
    case 'notInstalled':
      return "Alweice Hub isn't installed yet. On Linux, run `./install.sh` from the downloaded folder.";
  }
}

/** Splits text at backticks: odd-numbered parts are commands */
export const parts = (text: string): { text: string; code: boolean }[] =>
  text
    .split('`')
    .map((t, i) => ({ text: t, code: i % 2 === 1 }))
    .filter((p) => p.text !== '');
