import { describe, expect, it } from 'vitest';
import { decideRestart } from './restart.ts';

const SELF = '0.2.0';

describe('decideRestart', () => {
  it('reports a foreign program on the port', () => {
    expect(decideRestart({ state: 'foreign' }, SELF)).toBe('foreign');
  });

  it('starts this copy, keeps a core of the same version and replaces another version', () => {
    expect(decideRestart({ state: 'stopped' }, SELF)).toBe('start-self');
    expect(decideRestart({ state: 'running', version: SELF }, SELF)).toBe('none');
    expect(decideRestart({ state: 'running', version: '0.1.0' }, SELF)).toBe('restart-self');
  });
});
