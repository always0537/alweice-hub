export type Registered = 'none' | 'self' | 'other';
export type Running = { state: 'running'; version: string } | { state: 'stopped' } | { state: 'foreign' };
export type Action = 'none' | 'start-self' | 'restart-self' | 'install-self' | 'register-self' | 'start-registered' | 'foreign';
export type Mode = 'start' | 'install' | 'install-if-none';

/** What to do given who the login item starts and which core is running */
export function decideRestart(mode: Mode, registered: Registered, running: Running, selfVersion: string): Action {
  if (running.state === 'foreign') return 'foreign';
  // `start` always runs this copy itself, whatever the login item starts
  if (mode === 'start') return running.state === 'stopped' ? 'start-self' : running.version === selfVersion ? 'none' : 'restart-self';
  if (mode === 'install') {
    return running.state === 'running' && running.version === selfVersion ? 'register-self' : 'install-self';
  }
  if (registered === 'self') {
    if (running.state === 'stopped') return 'start-self';
    return running.version === selfVersion ? 'none' : 'restart-self';
  }
  if (registered === 'other') return running.state === 'running' ? 'none' : 'start-registered';
  return running.state === 'running' ? 'register-self' : 'install-self';
}
