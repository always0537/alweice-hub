import { describe, expect, it } from 'vitest';
import { quitter, type QuitDeps } from './quit.ts';

function fake(over: Partial<QuitDeps> = {}, windowOpen = true) {
  const calls: string[] = [];
  let release = () => {};
  const deps: QuitDeps = {
    halt: () => calls.push('halt'),
    windowOpen: () => windowOpen,
    writeState: (patch) => calls.push(`writeState ${JSON.stringify(patch)}`),
    closeWindow: () => calls.push('closeWindow'),
    removeTray: () => calls.push('removeTray'),
    stopCore: () =>
      new Promise<void>((r) => {
        calls.push('stopCore');
        release = r;
      }),
    exit: (code) => calls.push(`exit ${code}`),
    log: (text) => calls.push(`log ${text}`),
    ...over,
  };
  return { calls, deps, release: () => release() };
}

describe('quitter', () => {
  it('records the window, closes it, removes the tray, stops the core, clears the process, then exits', async () => {
    const f = fake();
    const q = quitter(f.deps);
    const done = q.quit();
    expect(q.quitting()).toBe(true);
    f.release();
    await done;
    expect(f.calls).toEqual([
      'halt',
      'writeState {"windowOpen":true}',
      'closeWindow',
      'removeTray',
      'stopCore',
      'writeState {"pid":null,"port":null}',
      'exit 0',
    ]);
  });

  it('records a closed window as closed', async () => {
    const f = fake({ stopCore: async () => {} }, false);
    await quitter(f.deps).quit();
    expect(f.calls[1]).toBe('writeState {"windowOpen":false}');
  });

  it('stops polling and restarting the core before anything else', async () => {
    const f = fake({ stopCore: async () => {} });
    await quitter(f.deps).quit();
    expect(f.calls[0]).toBe('halt');
  });

  it('ignores a second request while it quits', async () => {
    const f = fake();
    const q = quitter(f.deps);
    const first = q.quit();
    await q.quit();
    f.release();
    await first;
    expect(f.calls.filter((c) => c === 'stopCore')).toHaveLength(1);
    expect(f.calls.filter((c) => c === 'exit 0')).toHaveLength(1);
  });

  it('still exits when a step fails', async () => {
    const f = fake({
      writeState: () => {
        throw new Error('disk full');
      },
      stopCore: async () => {
        throw new Error('no answer');
      },
    });
    await quitter(f.deps).quit();
    expect(f.calls.at(-1)).toBe('exit 0');
    expect(f.calls.filter((c) => c.startsWith('log '))).toHaveLength(3);
  });
});
