/** What the desktop app sends the window on hub://state and returns from hub_state */

export type Kind = 'loading' | 'running' | 'stopped' | 'startFailed';

export type HubState = {
  kind: Kind;
  /** version and api are this app's (the core runs inside it); port is null until the core has one; atLogin is the desktop app's login item */
  core: { version: string; api: number; port: number | null; atLogin: boolean };
  log: string;
  /** A newer version and how its update is going; missing when there is none. The window ignores it while loading */
  update?: UpdateView;
};

export type UpdateView = { version: string; phase: 'available' | 'downloading' | 'failed'; log?: string };

export const KINDS: readonly Kind[] = ['loading', 'running', 'stopped', 'startFailed'];
