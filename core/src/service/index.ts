import { launchd } from './launchd.ts';
import { systemd } from './systemd.ts';
import type { ServiceManager } from './types.ts';
import { windows } from './windows.ts';

export function serviceManager(platform: NodeJS.Platform = process.platform): ServiceManager {
  if (platform === 'win32') return windows;
  if (platform === 'darwin') return launchd;
  return systemd;
}

export { lingering } from './systemd.ts';
export type { Launch, ServiceManager } from './types.ts';
