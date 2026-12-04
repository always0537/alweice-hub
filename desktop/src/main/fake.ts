import type { HubState } from '../hub-state.ts';

/** ALWEICE_HUB_FAKE_STATE, for trying the window during development; a packaged app ignores it */
export function fakeState(isPackaged: boolean, env: NodeJS.ProcessEnv): HubState | null {
  if (isPackaged) return null;
  const raw = env.ALWEICE_HUB_FAKE_STATE;
  return raw ? (JSON.parse(raw) as HubState) : null;
}
