/** What the main process sends the window on hub:state */

export type Kind = 'loading' | 'running' | 'stopped' | 'foreign' | 'startFailed' | 'incompatible';

export type HubState = {
  kind: Kind;
  /** version and api are the running core's, present only for running and incompatible; atLogin is the desktop app's login item */
  core: { port: number; atLogin: boolean; version?: string; api?: number };
  desktopVersion: string;
  minApi: number;
  maxApi: number;
  log?: string;
  /** A newer version and how its update is going; missing when there is none. The window ignores it while loading */
  update?: UpdateView;
};

/** reason installerRunning: Update was chosen while the last installer still runs */
export type UpdateView = { version: string; phase: 'available' | 'downloading' | 'failed'; log?: string; reason?: 'installerRunning' };

export const KINDS: readonly Kind[] = ['loading', 'running', 'stopped', 'foreign', 'startFailed', 'incompatible'];
