export type Notice = { title: string; body: string };

export const availableNotice = (version: string): Notice => ({
  title: `Alweice Hub ${version} is available`,
  body: `Choose "Update to v${version}" from the tray menu.`,
});

export const failedNotice = (log: string, reason?: 'installerRunning'): Notice => ({
  title: 'Update failed',
  body: reason === 'installerRunning' ? `The last installer is still running; try again later. See ${log}` : `See ${log}`,
});

type Shown = { on(event: 'click' | 'close' | 'failed', f: (...args: unknown[]) => void): unknown; show(): void; close(): void };

/** Electron's Notification, or a stand-in for tests */
export type NotificationApi = { isSupported(): boolean; create(n: Notice): Shown };

/**
 * Shows one notification at a time; a click opens the status window and nothing else. A notification that
 * can't be shown is only logged.
 */
export function notifier(api: NotificationApi, h: { open: () => void; log: (text: string) => void }): { show(n: Notice): void } {
  // Held until it closes: a notification nothing refers to can be collected along with its click handler
  let current: Shown | null = null;
  return {
    show(n) {
      if (!api.isSupported()) {
        h.log(`desktop app: notifications are not supported here: ${n.title}`);
        return;
      }
      try {
        current?.close();
        const shown = api.create(n);
        current = shown;
        shown.on('click', () => h.open());
        shown.on('close', () => {
          if (current === shown) current = null;
        });
        shown.on('failed', (_event, error) => h.log(`desktop app: could not show a notification: ${String(error)}`));
        shown.show();
      } catch (e) {
        h.log(`desktop app: could not show a notification: ${e instanceof Error ? e.message : String(e)}`);
      }
    },
  };
}
