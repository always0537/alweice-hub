// Default folder only: `agy acp` takes --gemini-dir but plain `agy` has no equivalent, so a conversation
// started with another folder couldn't be continued from the terminal.
import type { HostOps } from '../host/types.ts';
import { listAcpSessions, loadAcpHistory, startAcpSession } from './acp.ts';
import { detectCommand } from './common.ts';
import type { AgentAdapter } from './types.ts';

const defaultConfigDir = (host: HostOps) => host.join(host.homeDir, '.gemini');

async function isLoggedIn(host: HostOps, configDir: string) {
  return host.isFile(host.join(configDir, 'antigravity-cli', 'antigravity-oauth-token'));
}

export const agy: AgentAdapter = {
  kind: 'agy',
  label: 'Antigravity CLI',
  command: 'agy',
  protocol: 'acp',
  supportsConfigDir: false,
  autoMode: 'auto',

  defaultConfigDir,
  detect: (host) => detectCommand(host, 'agy'),
  findConfigDirs: async (host) => [{ dir: defaultConfigDir(host), loggedIn: await isLoggedIn(host, defaultConfigDir(host)) }],
  isLoggedIn,

  startSession: (opts, cb) => startAcpSession(opts, { args: ['acp'], env: opts.host.env() }, cb),
  loadHistory: (opts) => loadAcpHistory(opts, { args: ['acp'], env: opts.host.env() }),
  listSessions: (opts) => listAcpSessions(opts, { args: ['acp'], env: opts.host.env() }),
};
