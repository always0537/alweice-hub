/** Everything an agent module may do on a machine. local.ts implements it for this machine. */
/** A long-running child process spoken to line by line (stdio JSON-RPC) */
export interface HostProcess {
  writeLine(line: string): void;
  onLine(cb: (line: string) => void): void;
  onStderr(cb: (text: string) => void): void;
  /** error is set when the process failed to start */
  onExit(cb: (code: number | null, error?: Error) => void): void;
  kill(): void;
}

export interface DirEntry {
  name: string;
  dir: boolean;
  /** Bytes; 0 for folders */
  size: number;
  /** Last modified, ms since epoch */
  mtime: number;
}

export interface HostOps {
  platform: 'win32' | 'linux' | 'darwin' | string;
  homeDir: string;
  /** A copy of the machine's environment */
  env(): Record<string, string | undefined>;
  which(command: string): Promise<string | undefined>;
  /** stdout, or "" on failure or timeout. file and args must never contain user input */
  run(file: string, args: string[], timeoutMs: number): Promise<string>;
  /** file and args must never contain user input. env replaces the whole environment */
  spawn(file: string, args: string[], opts: { cwd: string; env: Record<string, string | undefined> }): HostProcess;
  isDir(path: string): Promise<boolean>;
  isFile(path: string): Promise<boolean>;
  readText(path: string): Promise<string | undefined>;
  /** Subfolder names, hidden ones included, sorted */
  listDirs(path: string): Promise<string[]>;
  /** Files and folders in path, unsorted; links are followed (a broken link is left out) */
  listEntries(path: string): Promise<DirEntry[]>;
  /** At most maxBytes from the start of the file, and its full size; undefined when it can't be read */
  readBytes(path: string, maxBytes: number): Promise<{ data: Uint8Array; size: number } | undefined>;
  /** undefined when path doesn't exist */
  stat(path: string): Promise<DirEntry | undefined>;
  /** Drives on Windows, / elsewhere */
  roots(): Promise<string[]>;
  /** Expands ~ and makes the path absolute */
  resolvePath(path: string): string;
  parentOf(path: string): string | null;
  join(...parts: string[]): string;
  samePath(a: string, b: string): boolean;
}
