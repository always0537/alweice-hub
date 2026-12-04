import { describe, expect, it } from 'vitest';
import { linuxLauncherTemplate, macLauncher, windowsLauncher } from './launcher.ts';

const lastLine = (s: string) => s.trimEnd().split(/\r?\n/).at(-1)!;

describe('windowsLauncher', () => {
  it('runs the core with the app exe as Node', () => {
    expect(windowsLauncher('Hub.exe')).toBe(
      [
        '@echo off',
        'setlocal',
        'set ELECTRON_RUN_AS_NODE=1',
        'set "ALWEICE_HUB_LAUNCHER=%~f0"',
        '"%~dp0..\\Hub.exe" "%~dp0..\\resources\\core\\dist\\cli.js" %*',
        '',
      ].join('\r\n'),
    );
  });

  it('uses CRLF line endings', () => {
    expect(windowsLauncher().replace(/\r\n/g, '')).not.toContain('\n');
  });
});

describe('macLauncher', () => {
  const sh = macLauncher('Hub');

  it('matches the expected script', () => {
    expect(sh).toBe(
      [
        '#!/bin/sh',
        'self=$0',
        'while [ -L "$self" ]; do',
        '  link=$(readlink "$self")',
        '  case $link in',
        '    /*) self=$link ;;',
        '    *) self=$(dirname "$self")/$link ;;',
        '  esac',
        'done',
        'bin=$(cd "$(dirname "$self")" && pwd)',
        'app=$(cd "$bin/../../.." && pwd)',
        'export ELECTRON_RUN_AS_NODE=1',
        'export ALWEICE_HUB_LAUNCHER="$bin/$(basename "$self")"',
        'exec "$app/Contents/MacOS/Hub" "$app/Contents/Resources/core/dist/cli.js" "$@"',
        '',
      ].join('\n'),
    );
  });

  it('follows symlinks without readlink -f and ends with exec', () => {
    expect(sh).toContain('while [ -L "$self" ]');
    expect(sh).not.toContain('readlink -f');
    expect(lastLine(sh)).toMatch(/^exec /);
    expect(sh).not.toContain('\r');
  });
});

describe('linuxLauncherTemplate', () => {
  const sh = linuxLauncherTemplate('hub-desktop');

  it('matches the expected template', () => {
    expect(sh).toBe(
      [
        '#!/bin/sh',
        'export ELECTRON_RUN_AS_NODE=1',
        'export ALWEICE_HUB_LAUNCHER="@@APP_DIR@@/bin/alweice-hub"',
        'exec "@@APP_DIR@@/hub-desktop" "@@APP_DIR@@/resources/core/dist/cli.js" "$@"',
        '',
      ].join('\n'),
    );
  });

  it('ends with exec', () => {
    expect(lastLine(sh)).toMatch(/^exec /);
    expect(sh).not.toContain('\r');
  });
});
