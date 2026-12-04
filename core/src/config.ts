import { homedir } from 'node:os';
import { join } from 'node:path';

// HUB_DATA_DIR and HUB_SERVICE_NAME exist for tests
export const dataDir = (): string => process.env.HUB_DATA_DIR || join(homedir(), '.alweice-hub');
export const logFile = (): string => join(dataDir(), 'logs', 'hub.log');
export const serviceName = (): string | undefined => process.env.HUB_SERVICE_NAME || undefined;

export const DEFAULT_HOST = '127.0.0.1';
export const DEFAULT_PORT = 7800;
export const STOP_HEADER = 'x-alweice-hub-stop';
