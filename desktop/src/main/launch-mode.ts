/** How the app was started: from the menu (normal), at login (background), by an installer after an update (resume), or by `alweice-hub stop` (quit) */
export type Mode = 'normal' | 'background' | 'resume' | 'quit';

export type Launch = { mode: Mode; port: number | null } | { error: string };

/** Reads only this app's own flags; Chromium switches, `.` and the program path are ignored */
export function launchMode(argv: readonly string[]): Launch {
  let port: number | null = null;
  let portError: string | null = null;
  const flags = new Set<string>();
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]!;
    if (a === '--port') {
      const raw = argv[++i] ?? '';
      const n = /^\d+$/.test(raw) ? Number(raw) : 0;
      if (n < 1 || n > 65535) portError = `--port needs a number from 1 to 65535, not ${raw}`;
      else port = n;
    } else if (a === '--background' || a === '--resume' || a === '--quit') flags.add(a);
  }
  if (flags.has('--quit')) return { mode: 'quit', port: null };
  if (portError) return { error: portError };
  const mode: Mode = flags.has('--resume') ? 'resume' : flags.has('--background') ? 'background' : 'normal';
  return { mode, port };
}

/** What the running copy does when another copy starts and finds it */
export function secondInstanceAction(argv: readonly string[], additionalData: unknown): 'quit' | 'none' | 'show' {
  if (typeof additionalData === 'object' && additionalData !== null && (additionalData as { quit?: unknown }).quit === true) return 'quit';
  return argv.includes('--background') ? 'none' : 'show';
}

/**
 * macOS sends activate when the app is opened again from Launchpad, Finder or the Dock, but also while it starts.
 * Ignored until the app is up; started with --background, the first one after that is ignored too.
 */
export function activateGate(background: boolean) {
  let ready = false;
  let skip = background;
  return {
    ready(): void {
      ready = true;
    },
    /** True when this activate should show the window */
    activate(): boolean {
      if (!ready) return false;
      if (skip) {
        skip = false;
        return false;
      }
      return true;
    },
  };
}
