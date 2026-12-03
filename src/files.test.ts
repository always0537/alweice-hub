import { describe, expect, it } from 'vitest';
import {
  ancestorsWithin,
  baseName,
  fileKey,
  formatSize,
  isMarkdown,
  isWithin,
  languageOf,
  nextActive,
  openTab,
  parentOf,
  parseKey,
  resolveRelative,
  type FileTab,
} from './files';

describe('languageOf', () => {
  it('maps extensions and special names to highlight.js languages', () => {
    expect(languageOf('D:\\repo\\src\\App.vue')).toBe('xml');
    expect(languageOf('/srv/server/api.ts')).toBe('typescript');
    expect(languageOf('/srv/ops/Dockerfile')).toBe('dockerfile');
    expect(languageOf('pyproject.toml')).toBe('ini');
    expect(languageOf('scripts/setup.ps1')).toBe('powershell');
  });

  it('leaves unknown files as plain text', () => {
    expect(languageOf('notes.txt')).toBeUndefined();
    expect(languageOf('LICENSE')).toBeUndefined();
  });
});

describe('isMarkdown', () => {
  it('knows markdown extensions', () => {
    expect(isMarkdown('README.md')).toBe(true);
    expect(isMarkdown('docs/a.MDX')).toBe(true);
    expect(isMarkdown('a.txt')).toBe(false);
  });
});

describe('formatSize', () => {
  it('uses the largest fitting unit', () => {
    expect(formatSize(512)).toBe('512 B');
    expect(formatSize(1536)).toBe('1.5 KB');
    expect(formatSize(20 * 1024 * 1024)).toBe('20 MB');
  });
});

describe('paths', () => {
  it('names the last part', () => {
    expect(baseName('D:\\repo\\a.ts')).toBe('a.ts');
    expect(baseName('/srv/repo/')).toBe('repo');
  });

  it('goes up one folder on Windows and POSIX', () => {
    expect(parentOf('D:\\repo\\src')).toBe('D:\\repo');
    expect(parentOf('D:\\repo')).toBe('D:\\');
    expect(parentOf('D:\\')).toBeNull();
    expect(parentOf('/srv/repo')).toBe('/srv');
    expect(parentOf('/srv')).toBe('/');
    expect(parentOf('/')).toBeNull();
  });

  it('lists the folders between a root and a file', () => {
    expect(ancestorsWithin('D:\\repo', 'D:\\repo\\a\\b\\c.ts')).toEqual(['D:\\repo\\a', 'D:\\repo\\a\\b']);
    expect(ancestorsWithin('D:\\repo\\', 'D:\\repo\\c.ts')).toEqual([]);
    expect(ancestorsWithin('/', '/srv/a.md')).toEqual(['/srv']);
    expect(ancestorsWithin('D:\\other', 'D:\\repo\\a\\c.ts')).toEqual([]);
  });

  it('knows whether a path is under a root', () => {
    expect(isWithin('D:\\repo', 'D:\\repo\\a\\b')).toBe(true);
    expect(isWithin('D:\\repo\\', 'D:\\repo')).toBe(true);
    expect(isWithin('D:\\repo', 'D:\\repository\\a')).toBe(false);
    expect(isWithin('/', '/srv/a')).toBe(true);
  });
});

describe('resolveRelative', () => {
  it('resolves against the folder of the markdown file', () => {
    expect(resolveRelative('D:\\docs\\guide\\a.md', 'img/shot.png')).toBe('D:\\docs\\guide\\img\\shot.png');
    expect(resolveRelative('/srv/docs/a.md', '../logo%20big.svg?raw#x')).toBe('/srv/logo big.svg');
    expect(resolveRelative('/srv/docs/a.md', './b.md')).toBe('/srv/docs/b.md');
    expect(resolveRelative('/srv/docs/a.md', '100%.png')).toBe('/srv/docs/100%.png');
    expect(resolveRelative('D:\\a.md', 'b.png')).toBe('D:\\b.png');
  });

  it('leaves links that are not relative paths alone', () => {
    for (const target of ['https://x.dev/a.png', 'mailto:a@b.c', '#section', '/abs/path.png', '//cdn/x.png', 'data:image/png;base64,xx', 'C:\\x.png']) {
      expect(resolveRelative('/srv/docs/a.md', target), target).toBeNull();
    }
    expect(resolveRelative('/a.md', '../../outside.png')).toBeNull();
  });
});

describe('file keys', () => {
  it('round-trip a machine and a Windows path', () => {
    expect(parseKey(fileKey('local', 'D:\\a\\b.md'))).toEqual({ machineId: 'local', path: 'D:\\a\\b.md' });
  });
});

describe('file tabs', () => {
  const tabs = (...spec: string[]): FileTab[] => spec.map((s) => ({ key: s.replace('*', ''), pinned: !s.endsWith('*') }));

  it('replaces the preview tab with the next single-clicked file', () => {
    expect(openTab(tabs('a', 'b*'), 'a', 'c', false)).toEqual(tabs('a', 'c*'));
  });

  it('adds a pinned tab after the active one when there is no preview tab', () => {
    expect(openTab(tabs('a', 'b'), 'a', 'c', true)).toEqual(tabs('a', 'c', 'b'));
    expect(openTab(tabs('a'), null, 'c', false)).toEqual(tabs('a', 'c*'));
  });

  it('reuses an open tab and pins it on double click', () => {
    const open = tabs('a', 'b*');
    expect(openTab(open, 'a', 'b', false)).toBe(open);
    expect(openTab(open, 'a', 'b', true)).toEqual(tabs('a', 'b'));
  });

  it('moves to the neighbour when the active tab closes, and back to the conversation after the last', () => {
    expect(nextActive(tabs('a', 'b', 'c'), 'b', 'b')).toBe('c');
    expect(nextActive(tabs('a', 'b', 'c'), 'c', 'c')).toBe('b');
    expect(nextActive(tabs('a', 'b'), 'a', 'b')).toBe('a');
    expect(nextActive(tabs('a'), 'a', 'a')).toBeNull();
  });
});
