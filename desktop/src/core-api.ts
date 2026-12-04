// A copy of the core's types (core/src/ensure.ts, status.ts, probe.ts, stop.ts, desktop-file.ts,
// service/desktop-login-item.ts, npm-copy.ts); the desktop app loads the core's files at run time

export type EnsureResult =
  | { ok: true; action: string; message: string }
  | { ok: false; reason: 'foreign' | 'start-failed' | 'autostart-failed'; message: string; log: string };

export type StatusJson = {
  version: string;
  api: number;
  port: number;
  state: 'running' | 'stopped' | 'foreign';
  runningVersion?: string;
  runningApi?: number;
  pid?: number;
  runningExecPath?: string;
  manager: string;
  autostart: boolean | null;
  linger: boolean | null;
  launcher: string[] | null;
  dataDir: string;
  log: string;
};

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
  getStatus(port: number): Promise<StatusJson>;
  ensure(options: { port: number; mode: EnsureMode }): Promise<EnsureResult>;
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
