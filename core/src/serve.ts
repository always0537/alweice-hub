import { processStartedAt, removeCoreFileIfMine, writeCoreFile } from './core-file.ts';
import { alive } from './proc.ts';
import { startServer } from './server.ts';

export type ServeResult = { ok: true; close(): Promise<void> } | { ok: false; error: NodeJS.ErrnoException };

const PARENT_CHECK_MS = 1000;

/**
 * Serves on the port and records this process in core.json. A stop request, SIGINT/SIGTERM or the end of
 * parentPid closes the server, removes core.json and exits 0. Does not exit when the port can't be bound.
 */
export async function serve(port: number, { parentPid }: { parentPid?: number } = {}): Promise<ServeResult> {
  let shuttingDown = false;
  const shutdown = () => {
    if (shuttingDown) return;
    shuttingDown = true;
    void close().finally(() => process.exit(0));
  };

  let server: Awaited<ReturnType<typeof startServer>>;
  try {
    server = await startServer({ port, onStop: shutdown });
  } catch (e) {
    return { ok: false, error: e as NodeJS.ErrnoException };
  }
  const close = async () => {
    await server.close();
    removeCoreFileIfMine(process.pid);
  };

  if (!writeCoreFile({ pid: process.pid, port, startedAt: processStartedAt() })) {
    console.error('Could not write core.json; alweice-hub stop can only ask this core to stop, not force it.');
  }
  for (const signal of ['SIGINT', 'SIGTERM'] as const) process.once(signal, shutdown);
  if (parentPid !== undefined) {
    // However the parent ends (quit, crash, killed), the core follows within about a second
    setInterval(() => {
      if (!alive(parentPid)) shutdown();
    }, PARENT_CHECK_MS).unref();
  }
  // For tests only, like HUB_DATA_DIR: a core that holds its port but never answers again
  if (process.env.ALWEICE_HUB_TEST_HANG === '1') {
    setTimeout(() => {
      for (;;);
    }, 500);
  }
  return { ok: true, close };
}
