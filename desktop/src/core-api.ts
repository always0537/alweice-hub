// A copy of the core's types (core/src/ensure.ts, core/src/status.ts); the desktop app loads the core's files at run time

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

export type CoreApi = {
  getStatus(port: number): Promise<StatusJson>;
  ensure(options: { port: number; mode: EnsureMode }): Promise<EnsureResult>;
  logFile(): string;
};
