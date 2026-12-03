import hljs from 'highlight.js/lib/common';
import dockerfile from 'highlight.js/lib/languages/dockerfile';
import powershell from 'highlight.js/lib/languages/powershell';

hljs.registerLanguage('dockerfile', dockerfile);
hljs.registerLanguage('powershell', powershell);

const LANGUAGE_BY_EXT: Record<string, string> = {
  ts: 'typescript',
  tsx: 'typescript',
  mts: 'typescript',
  cts: 'typescript',
  js: 'javascript',
  jsx: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  vue: 'xml',
  html: 'xml',
  htm: 'xml',
  svg: 'xml',
  xml: 'xml',
  md: 'markdown',
  markdown: 'markdown',
  json: 'json',
  jsonl: 'json',
  yml: 'yaml',
  yaml: 'yaml',
  toml: 'ini',
  ini: 'ini',
  cfg: 'ini',
  sh: 'bash',
  bash: 'bash',
  zsh: 'bash',
  ps1: 'powershell',
  py: 'python',
  rb: 'ruby',
  go: 'go',
  rs: 'rust',
  java: 'java',
  kt: 'kotlin',
  kts: 'kotlin',
  swift: 'swift',
  c: 'c',
  h: 'c',
  cpp: 'cpp',
  cc: 'cpp',
  hpp: 'cpp',
  cs: 'csharp',
  php: 'php',
  sql: 'sql',
  css: 'css',
  scss: 'scss',
  less: 'less',
  diff: 'diff',
  patch: 'diff',
  lua: 'lua',
  r: 'r',
  pl: 'perl',
};

const LANGUAGE_BY_NAME: Record<string, string> = {
  dockerfile: 'dockerfile',
  makefile: 'makefile',
};

export const extOf = (name: string) => (name.includes('.') ? (name.split('.').pop() ?? '').toLowerCase() : '');
export const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
const sepOf = (path: string) => (path.includes('\\') ? '\\' : '/');

/** The highlight.js language for a file name, or undefined for plain text */
export function languageOf(name: string): string | undefined {
  const lang = LANGUAGE_BY_NAME[baseName(name).toLowerCase()] ?? LANGUAGE_BY_EXT[extOf(name)];
  return lang && hljs.getLanguage(lang) ? lang : undefined;
}

export const isMarkdown = (name: string) => ['md', 'markdown', 'mdx'].includes(extOf(name));

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB'];
  let n = bytes / 1024;
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n < 10 ? n.toFixed(1) : Math.round(n)} ${units[i]}`;
}

/** The folder holding an absolute path; null at a drive or / */
export function parentOf(path: string): string | null {
  const sep = sepOf(path);
  const parts = path.split(/[\\/]/);
  while (parts.length > 1 && parts.at(-1) === '') parts.pop();
  if (parts.length <= 1 || (parts.length === 2 && parts[0] === '' && parts[1] === '')) return null;
  parts.pop();
  if (parts.length === 1) return parts[0] === '' ? sep : `${parts[0]}${sep}`;
  return parts.join(sep);
}

/** Folders between root and the file, outermost first; empty when the file is not under root */
export function ancestorsWithin(root: string, path: string): string[] {
  const out: string[] = [];
  for (let p = parentOf(path); p; p = parentOf(p)) {
    if (trimSep(p) === trimSep(root)) return out;
    out.unshift(p);
  }
  return [];
}

const trimSep = (p: string) => p.replace(/[\\/]+$/, '');

/** path is root or somewhere below it */
export function isWithin(root: string, path: string) {
  for (let p: string | null = path; p; p = parentOf(p)) if (trimSep(p) === trimSep(root)) return true;
  return false;
}

/** A link or image in a markdown file, resolved against the file's folder; null when it is not a relative path */
export function resolveRelative(fromFile: string, target: string): string | null {
  if (!target || /^([a-z][a-z0-9+.-]*:|\/\/|#|\/|\\)/i.test(target)) return null;
  let clean = target.split(/[?#]/)[0];
  try {
    clean = decodeURIComponent(clean);
  } catch {
    // A stray % is kept as written
  }
  let dir = parentOf(fromFile);
  if (!dir) return null;
  const sep = sepOf(fromFile);
  for (const p of clean.split(/[\\/]/)) {
    if (!p || p === '.') continue;
    if (p === '..') {
      dir = parentOf(dir);
      if (!dir) return null;
    } else dir = dir.endsWith(sep) ? dir + p : dir + sep + p;
  }
  return dir;
}

/** A file is named by its machine and absolute path; machine ids never contain ':' */
export const fileKey = (machineId: string, path: string) => `${machineId}:${path}`;
export function parseKey(key: string) {
  const i = key.indexOf(':');
  return { machineId: key.slice(0, i), path: key.slice(i + 1) };
}

export interface FileTab {
  key: string;
  /** A preview tab is replaced by the next file opened with a single click */
  pinned: boolean;
}

/** Opening a file: reuse its tab, else replace the preview tab, else add one after the active tab */
export function openTab(tabs: FileTab[], active: string | null, key: string, pin: boolean): FileTab[] {
  const existing = tabs.find((t) => t.key === key);
  if (existing) return pin && !existing.pinned ? tabs.map((t) => (t === existing ? { ...t, pinned: true } : t)) : tabs;
  const tab = { key, pinned: pin };
  const preview = tabs.findIndex((t) => !t.pinned);
  if (preview >= 0) return tabs.map((t, i) => (i === preview ? tab : t));
  const at = tabs.findIndex((t) => t.key === active);
  return at >= 0 ? [...tabs.slice(0, at + 1), tab, ...tabs.slice(at + 1)] : [...tabs, tab];
}

/** Closing a tab: which tab becomes active (null = the conversation) */
export function nextActive(tabs: FileTab[], active: string | null, closing: string): string | null {
  if (active !== closing) return active;
  const i = tabs.findIndex((t) => t.key === closing);
  const rest = tabs.filter((t) => t.key !== closing);
  return rest[Math.min(i, rest.length - 1)]?.key ?? null;
}
