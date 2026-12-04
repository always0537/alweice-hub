/** The executable names electron-builder produces (productName on Windows and macOS, linux.executableName on Linux) */
export const WIN_EXE = 'Alweice Hub.exe';
export const MAC_EXE = 'Alweice Hub';
export const LINUX_EXE = 'alweice-hub-desktop';

/** Replaced by install.sh with the folder the app is installed in */
export const APP_DIR_PLACEHOLDER = '@@APP_DIR@@';

/** <install dir>\bin\alweice-hub.cmd */
export function windowsLauncher(exe: string = WIN_EXE): string {
  return [
    '@echo off',
    'setlocal',
    'set ELECTRON_RUN_AS_NODE=1',
    'set "ALWEICE_HUB_LAUNCHER=%~f0"',
    `"%~dp0..\\${exe}" "%~dp0..\\resources\\core\\dist\\cli.js" %*`,
    '',
  ].join('\r\n');
}

/** Alweice Hub.app/Contents/Resources/bin/alweice-hub; usually started through a symlink in ~/.local/bin */
export function macLauncher(exe: string = MAC_EXE): string {
  return [
    '#!/bin/sh',
    // readlink -f is missing from older macOS versions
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
    // exec: launchd's SIGTERM has to reach the core itself
    `exec "$app/Contents/MacOS/${exe}" "$app/Contents/Resources/core/dist/cli.js" "$@"`,
    '',
  ].join('\n');
}

/** install.sh writes this to <install dir>/bin/alweice-hub with the placeholder replaced */
export function linuxLauncherTemplate(exe: string = LINUX_EXE): string {
  const dir = APP_DIR_PLACEHOLDER;
  return [
    '#!/bin/sh',
    'export ELECTRON_RUN_AS_NODE=1',
    `export ALWEICE_HUB_LAUNCHER="${dir}/bin/alweice-hub"`,
    // exec: systemd's stop has to reach the core itself
    `exec "${dir}/${exe}" "${dir}/resources/core/dist/cli.js" "$@"`,
    '',
  ].join('\n');
}
