import { describe, expect, it, vi } from 'vitest';
import { denyNavigation, denyWindowOpen, restrictContents, webPreferences } from './window.ts';

describe('window restrictions', () => {
  it('isolates and sandboxes the page', () => {
    expect(webPreferences('/p/preload.cjs')).toEqual({
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      preload: '/p/preload.cjs',
    });
  });

  it('refuses every navigation and new window', () => {
    const event = { preventDefault: vi.fn() };
    denyNavigation(event);
    expect(event.preventDefault).toHaveBeenCalledOnce();
    expect(denyWindowOpen()).toEqual({ action: 'deny' });
  });

  it('wires the handlers into the web contents', () => {
    const handlers = new Map<string, (e: { preventDefault(): void }) => void>();
    let openHandler: (() => unknown) | null = null;
    const contents = {
      on: (name: string, fn: (e: { preventDefault(): void }) => void) => handlers.set(name, fn),
      setWindowOpenHandler: (fn: () => unknown) => {
        openHandler = fn;
      },
    };
    restrictContents(contents as unknown as Parameters<typeof restrictContents>[0]);
    const event = { preventDefault: vi.fn() };
    handlers.get('will-navigate')!(event);
    expect(event.preventDefault).toHaveBeenCalledOnce();
    expect(openHandler!()).toEqual({ action: 'deny' });
  });
});
