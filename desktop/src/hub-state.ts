/** What the main process sends the window on hub:state */

export type Kind = 'loading' | 'running' | 'stopped' | 'foreign' | 'startFailed' | 'incompatible';

export type Notice = 'autostartFailed' | 'autostartUnavailable' | 'wrongLocation' | 'notInstalled';

export type HubState = {
  kind: Kind;
  notices: Notice[];
  /** version and api are the running core's, present only for running and incompatible */
  core: { port: number; autostart: boolean | null; version?: string; api?: number };
  desktopVersion: string;
  minApi: number;
  maxApi: number;
  log?: string;
};

export const KINDS: readonly Kind[] = ['loading', 'running', 'stopped', 'foreign', 'startFailed', 'incompatible'];
export const NOTICES: readonly Notice[] = ['autostartFailed', 'autostartUnavailable', 'wrongLocation', 'notInstalled'];
