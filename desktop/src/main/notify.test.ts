import { describe, expect, it } from 'vitest';
import { availableNotice, failedNotice, notifier, type Notice, type NotificationApi } from './notify.ts';

function fakeApi(supported = true, throws = false) {
  const created: { n: Notice; handlers: Record<string, ((...a: unknown[]) => void)[]>; shown: boolean; closed: boolean }[] = [];
  const api: NotificationApi = {
    isSupported: () => supported,
    create(n) {
      if (throws) throw new Error('no notification server');
      const c = { n, handlers: {} as Record<string, ((...a: unknown[]) => void)[]>, shown: false, closed: false };
      created.push(c);
      return {
        on: (event, f) => (c.handlers[event] ??= []).push(f),
        show: () => void (c.shown = true),
        close: () => void (c.closed = true),
      };
    },
  };
  return { api, created };
}

describe('notifier', () => {
  it('words the new-version and failure notifications', () => {
    expect(availableNotice('0.3.0')).toEqual({ title: 'Alweice Hub 0.3.0 is available', body: 'Choose "Update to v0.3.0" from the tray menu.' });
    expect(failedNotice('/data/logs')).toEqual({ title: 'Update failed', body: 'See /data/logs' });
    expect(failedNotice('/data/logs', 'installerRunning')).toEqual({ title: 'Update failed', body: 'The last installer is still running; try again later. See /data/logs' });
  });

  it('opens the status window on a click and does nothing else', () => {
    const { api, created } = fakeApi();
    const calls: string[] = [];
    notifier(api, { open: () => calls.push('open'), log: (t) => calls.push(t) }).show(availableNotice('0.3.0'));
    expect(created[0]!.shown).toBe(true);
    for (const f of created[0]!.handlers.click ?? []) f();
    expect(calls).toEqual(['open']);
  });

  it('only logs where notifications are not supported or fail', () => {
    for (const [supported, throws] of [[false, false], [true, true]] as const) {
      const { api, created } = fakeApi(supported, throws);
      const logs: string[] = [];
      expect(() => notifier(api, { open: () => {}, log: (t) => logs.push(t) }).show(failedNotice('/l'))).not.toThrow();
      expect(created).toHaveLength(0);
      expect(logs).toHaveLength(1);
    }
    const { api, created } = fakeApi();
    const logs: string[] = [];
    notifier(api, { open: () => {}, log: (t) => logs.push(t) }).show(failedNotice('/l'));
    for (const f of created[0]!.handlers.failed ?? []) f({}, 'denied');
    expect(logs[0]).toContain('denied');
  });

  it('closes the one before showing another, so two are never up at once', () => {
    const { api, created } = fakeApi();
    const n = notifier(api, { open: () => {}, log: () => {} });
    n.show(availableNotice('0.3.0'));
    n.show(failedNotice('/l'));
    expect(created.map((c) => c.closed)).toEqual([true, false]);
  });
});
