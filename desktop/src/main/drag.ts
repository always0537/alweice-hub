/** Remembers the files of the last drag the app started, so a drop can tell its own drags from the file manager's */
export function dragRegistry() {
  let last: Set<string> | null = null;
  return {
    started(paths: readonly string[]): void {
      last = new Set(paths);
    },
    /** The same paths as the last drag the app started, in any order */
    isHubDrag(paths: readonly string[]): boolean {
      if (!last || paths.length === 0) return false;
      const given = new Set(paths);
      return given.size === last.size && [...given].every((p) => last!.has(p));
    },
  };
}

/** The paths a window sent: a non-empty list of strings, or null */
export function pathList(v: unknown): string[] | null {
  return Array.isArray(v) && v.length > 0 && v.every((p) => typeof p === 'string' && p !== '') ? (v as string[]) : null;
}
