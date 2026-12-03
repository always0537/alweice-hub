import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { localHost } from '../host/local.ts';
import { cmdShimTarget, unwrapCmdShim } from './common.ts';

// What npm's cmd-shim writes for a JS bin and for a native one
const jsShim = `@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0

IF EXIST "%dp0%\\node.exe" (
  SET "_prog=%dp0%\\node.exe"
) ELSE (
  SET "_prog=node"
  SET PATHEXT=%PATHEXT:;.JS;=;%
)

endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js" %*
`;
const exeShim = `@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0
"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe"   %*
`;
const oldShim = `@IF EXIST "%~dp0\\node.exe" (
  "%~dp0\\node.exe"  "%~dp0\\node_modules\\@anthropic-ai\\claude-code\\cli.js" %*
) ELSE (
  node  "%~dp0\\node_modules\\@anthropic-ai\\claude-code\\cli.js" %*
)
`;

describe('cmdShimTarget', () => {
  it('finds what an npm wrapper runs', () => {
    expect(cmdShimTarget(jsShim)).toBe('node_modules\\@anthropic-ai\\claude-code\\cli.js');
    expect(cmdShimTarget(exeShim)).toBe('node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe');
    expect(cmdShimTarget(oldShim)).toBe('node_modules\\@anthropic-ai\\claude-code\\cli.js');
  });

  it('returns null for other batch files', () => {
    expect(cmdShimTarget('@echo off\r\nclaude-real.exe %*\r\n')).toBeNull();
  });
});

describe('unwrapCmdShim', () => {
  it('resolves the wrapper next to its target and leaves programs alone', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'shim-'));
    const target = join(dir, 'node_modules', '@anthropic-ai', 'claude-code', 'cli.js');
    mkdirSync(join(target, '..'), { recursive: true });
    writeFileSync(target, '');
    writeFileSync(join(dir, 'claude.cmd'), jsShim);
    writeFileSync(join(dir, 'broken.cmd'), exeShim);

    expect(await unwrapCmdShim(localHost, join(dir, 'claude.cmd'))).toBe(localHost.join(dir, 'node_modules\\@anthropic-ai\\claude-code\\cli.js'));
    expect(await unwrapCmdShim(localHost, join(dir, 'broken.cmd'))).toBeNull();
    expect(await unwrapCmdShim(localHost, '/usr/bin/claude')).toBe('/usr/bin/claude');
  });
});
