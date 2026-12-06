// A sandboxed preload can't be an ES module (https://www.electronjs.org/docs/latest/tutorial/esm#preload-scripts)
import type { HubState } from '../hub-state.ts';

const { contextBridge, ipcRenderer } = require('electron') as typeof import('electron');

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
});
