import type { HostOps } from '../host/types.ts';
import { listClaudeSessions, loadClaudeHistory, startClaudeSession } from './claude-session.ts';
import { detectCommand, homeDirsMatching, jsonHasKey, unwrapCmdShim } from './common.ts';
import type { AgentAdapter } from './types.ts';

const defaultConfigDir = (host: HostOps) => host.join(host.homeDir, '.claude');

async function isLoggedIn(host: HostOps, configDir: string) {
  // The default folder keeps .claude.json in the home directory; a CLAUDE_CONFIG_DIR folder keeps it inside
  const isDefault = host.samePath(configDir, defaultConfigDir(host));
  const json = isDefault ? host.join(host.homeDir, '.claude.json') : host.join(configDir, '.claude.json');
  return (await host.isFile(host.join(configDir, '.credentials.json'))) || (await jsonHasKey(host, json, 'oauthAccount'));
}

export const claude: AgentAdapter = {
  kind: 'claude',
  label: 'Claude Code',
  command: 'claude',
  protocol: 'claude-sdk',
  supportsConfigDir: true,
  autoMode: 'auto',

  defaultConfigDir,
  async detect(host) {
    const found = await detectCommand(host, 'claude');
    // The SDK can't start npm's .cmd wrapper on Windows
    return found && { ...found, path: (await unwrapCmdShim(host, found.path)) ?? found.path };
  },

  async findConfigDirs(host) {
    const dirs = await homeDirsMatching(host, /^\.claude(-.+)?$/, defaultConfigDir(host));
    return Promise.all(dirs.map(async (dir) => ({ dir, loggedIn: await isLoggedIn(host, dir) })));
  },

  isLoggedIn,

  startSession: startClaudeSession,
  loadHistory: loadClaudeHistory,
  listSessions: listClaudeSessions,
};
