import type { WebContents, WebPreferences } from 'electron';

export function webPreferences(preload: string): WebPreferences {
  return { contextIsolation: true, nodeIntegration: false, sandbox: true, preload };
}

export const denyNavigation = (event: { preventDefault(): void }): void => event.preventDefault();

export const denyWindowOpen = (): { action: 'deny' } => ({ action: 'deny' });

/** The window only ever shows the page bundled with the app */
export function restrictContents(contents: Pick<WebContents, 'on' | 'setWindowOpenHandler'>): void {
  contents.on('will-navigate', denyNavigation);
  contents.setWindowOpenHandler(denyWindowOpen);
}
