// A copy of the core's types (core/src/ensure.ts, probe.ts, stop.ts, desktop-file.ts,
// service/desktop-login-item.ts, npm-copy.ts); the desktop app loads the core's files at run time

export type EnsureResult =
  | { ok: true; action: string; message: string }
  | { ok: false; reason: 'foreign' | 'start-failed' | 'autostart-failed'; message: string; log: string };

export type EnsureMode = 'start' | 'install' | 'install-if-none';

export type Probe = { state: 'running'; version: string; api: number; pid: number; execPath?: string } | { state: 'stopped' } | { state: 'foreign' };

export type StopResult = { ok: boolean; foreign: boolean; message: string };

export type DesktopFile = { app: string; pid: number | null; startedAt: string | null; port: number | null; windowOpen: boolean };

export type DesktopLoginItem = {
  read(): Promise<boolean>;
  /** macOS only; app is the .app bundle */
  register(app: string, port?: number): Promise<void>;
};

export type CoreApi = {
  logFile(): string;
  /** The header a stop request must carry */
  stopHeader: string;
  probe(port: number): Promise<Probe>;
  stopCore(port: number): Promise<StopResult>;
  readDesktopFile(): DesktopFile | null;
  writeDesktopFile(patch: Partial<DesktopFile>): DesktopFile;
  desktopLoginItem: DesktopLoginItem;
  npmCopyPresent(options: { pathDirs: string[]; exclude: string[] }): Promise<boolean>;
  loginShellPath(): Promise<string[]>;
};
