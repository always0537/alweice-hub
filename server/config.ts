import { homedir } from 'node:os';
import { join } from 'node:path';

// HUB_DATA_DIR: tests point it at a temp folder
export const HUB_DIR = process.env.HUB_DATA_DIR || join(homedir(), '.alweice-agent-hub');
export const LOG_FILE = join(HUB_DIR, 'logs', 'hub.log');

export const DEFAULT_HOST = '127.0.0.1';
export const DEFAULT_PORT = 7800;
export const STOP_HEADER = 'x-alweice-hub-stop';
