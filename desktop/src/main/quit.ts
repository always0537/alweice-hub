export type QuitDeps = {
  /** Stops polling and restarting the core; runs before anything else */
  halt(): void;
  windowOpen(): boolean;
  writeState(patch: { windowOpen: boolean } | { pid: null; port: null }): void;
  closeWindow(): void;
  removeTray(): void;
  /** Asks the core to stop and forces it when it does not */
  stopCore(): Promise<void>;
  exit(code: number): void;
  log(text: string): void;
};

/** The one way the app ends: window, tray, core, then the process; a second request while quitting is ignored */
export function quitter(d: QuitDeps) {
  let quitting = false;
  const step = (name: string, f: () => void) => {
    try {
      f();
    } catch (e) {
      d.log(`desktop app: quit: ${name} failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  };
  return {
    quitting: (): boolean => quitting,
    async quit(): Promise<void> {
      if (quitting) return;
      quitting = true;
      step('halt', d.halt);
      step('record the window', () => d.writeState({ windowOpen: d.windowOpen() }));
      step('close the window', d.closeWindow);
      step('remove the tray icon', d.removeTray);
      try {
        await d.stopCore();
      } catch (e) {
        d.log(`desktop app: quit: stopping the core failed: ${e instanceof Error ? e.message : String(e)}`);
      }
      step('clear the process', () => d.writeState({ pid: null, port: null }));
      d.exit(0);
    },
  };
}
