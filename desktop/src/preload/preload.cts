// A sandboxed preload can't be an ES module (https://www.electronjs.org/docs/latest/tutorial/esm#preload-scripts)
import type { HubState } from '../hub-state.ts';

const { contextBridge, ipcRenderer, webUtils } = require('electron') as typeof import('electron');

contextBridge.exposeInMainWorld('hub', {
  onState(cb: (state: HubState) => void): void {
    ipcRenderer.on('hub:state', (_event, state: HubState) => cb(state));
  },
  refresh(): void {
    ipcRenderer.send('hub:refresh');
  },
  update(): void {
    ipcRenderer.send('hub:update');
  },
  startFileDrag(paths: string[]): void {
    ipcRenderer.send('win:startFileDrag', paths);
  },
  isHubDrag(paths: string[]): Promise<boolean> {
    return ipcRenderer.invoke('win:isHubDrag', paths);
  },
  // File.path is gone since Electron 32 (https://www.electronjs.org/docs/latest/breaking-changes#removed-filepath)
  pathForFile(file: File): string {
    return webUtils.getPathForFile(file);
  },
  dragPrototype(): Promise<{ dir: string; names: string[] }> {
    return ipcRenderer.invoke('drag:prototype');
  },
  dragLog(text: string): void {
    ipcRenderer.send('drag:log', text);
  },
});
