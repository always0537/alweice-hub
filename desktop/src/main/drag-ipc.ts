import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ipcMain, nativeImage, type NativeImage } from 'electron';
import { dragRegistry, pathList } from './drag.ts';
import { asset } from './tray.ts';

/** File drags start in the main process, so one gesture reaches other panels and the system's file manager */
export function registerDragIpc(): void {
  const drags = dragRegistry();
  // The 1024×1024 app icon as is would be a huge drag image on Windows; macOS refuses an empty one
  let icon: NativeImage | null = null;
  ipcMain.on('win:startFileDrag', (event, raw: unknown) => {
    const files = pathList(raw);
    if (!files) return;
    drags.started(files);
    icon ??= nativeImage.createFromPath(asset('icon.png')).resize({ width: 32 });
    event.sender.startDrag({ file: files[0]!, files, icon });
  });
  ipcMain.handle('win:isHubDrag', (_event, raw: unknown) => {
    const paths = pathList(raw);
    return paths ? drags.isHubDrag(paths) : false;
  });
}

/** The drag prototype: three files in a new temporary folder, and a channel for the window to log drops */
export function registerDragPrototype(log: (text: string) => void): void {
  const dir = mkdtempSync(join(tmpdir(), 'alweice-drag-'));
  const names = ['one.txt', 'two.txt', 'three.txt'];
  for (const n of names) writeFileSync(join(dir, n), `${n}\n`);
  log(`drag prototype: dir ${dir}`);
  ipcMain.handle('drag:prototype', () => ({ dir, names }));
  ipcMain.on('drag:log', (_event, text: unknown) => {
    if (typeof text === 'string') log(`drag prototype: ${text.slice(0, 4000)}`);
  });
}
