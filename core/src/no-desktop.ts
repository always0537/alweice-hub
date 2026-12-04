import { run } from './service/types.ts';

/** True where the desktop app can't show up: an SSH session, or (macOS) outside the logged-in GUI session, or (Linux) no display */
export async function noDesktop(env: NodeJS.ProcessEnv, platform: NodeJS.Platform): Promise<boolean> {
  if (platform === 'linux') return !env.DISPLAY && !env.WAYLAND_DISPLAY;
  if (env.SSH_CONNECTION || env.SSH_TTY) return true;
  if (platform !== 'darwin') return false;
  const r = await run('launchctl', ['managername'], { timeoutMs: 5000 });
  // When launchctl itself fails, start's own time limit still catches a desktop app that can't start
  return r.code === 0 && r.stdout.trim() !== 'Aqua';
}
