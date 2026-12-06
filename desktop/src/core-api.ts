// A copy of the core's types (core/src/probe.ts, stop.ts, desktop-file.ts,
// service/desktop-login-item.ts, npm-copy.ts, update-file.ts, update-manifest.ts, semver.ts); the desktop app
// loads the core's files at run time

export type Probe = { state: 'running'; version: string; api: number; pid: number; execPath?: string } | { state: 'stopped' } | { state: 'foreign' };

export type StopResult = { ok: boolean; foreign: boolean; message: string };

export type DesktopFile = { app: string; pid: number | null; startedAt: string | null; port: number | null; windowOpen: boolean };

export type DesktopLoginItem = {
  read(): Promise<boolean>;
  /** macOS only; app is the .app bundle */
  register(app: string, port?: number): Promise<void>;
  /** The --port the login item starts the app with, or null */
  port(): Promise<number | null>;
};

export type UpdateFile = {
  attemptedAt?: string | null;
  checkedAt?: string | null;
  latest?: string | null;
  notified?: string | null;
  pending?: { version: string; download: string; startedAt: string } | null;
  failed?: { log: string } | null;
};

export type PlatformKey = 'win-x64' | 'mac-arm64' | 'mac-x64' | 'linux-x64' | 'linux-arm64';
export type ManifestFile = { name: string; sha256: string; size: number };
export type Manifest = { schema: 1; version: string; files: Record<PlatformKey, ManifestFile> };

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
  readUpdateFile(): UpdateFile;
  /** Merges the patch and replaces the file in one rename; throws when it can't */
  writeUpdateFile(patch: Partial<UpdateFile>): UpdateFile;
  verifyManifest(text: string, publicKeyPem: string): Manifest | { error: string };
  platformKey(platform: NodeJS.Platform, arch: string): PlatformKey | null;
  isNewer(a: string, b: string): boolean;
};
