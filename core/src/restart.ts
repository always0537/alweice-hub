export type Running = { state: 'running'; version: string } | { state: 'stopped' } | { state: 'foreign' };
export type Action = 'none' | 'start-self' | 'restart-self' | 'foreign';

/** What `start` does given which core is running: a core of another version is replaced by this one */
export function decideRestart(running: Running, selfVersion: string): Action {
  if (running.state === 'foreign') return 'foreign';
  if (running.state === 'stopped') return 'start-self';
  return running.version === selfVersion ? 'none' : 'restart-self';
}
