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
};

export const KINDS: readonly Kind[] = ['loading', 'running', 'stopped', 'foreign', 'startFailed', 'incompatible'];
