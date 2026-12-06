import { describe, expect, it } from 'vitest';
import { isNewer, parseVersion } from './semver.ts';

describe('parseVersion', () => {
  it('reads x.y.z', () => {
    expect(parseVersion('0.1.0')).toEqual([0, 1, 0]);
    expect(parseVersion('10.20.30')).toEqual([10, 20, 30]);
  });

  it.each(['v0.1.0', '0.1', '0.1.0-beta', '01.2.3', '1.2.3.4', '', ' 1.2.3', 'a.b.c'])('rejects %j', (s) => {
    expect(parseVersion(s)).toBeNull();
  });
});

describe('isNewer', () => {
  it('compares each part as a number', () => {
    expect(isNewer('0.10.0', '0.9.9')).toBe(true);
    expect(isNewer('1.0.0', '0.99.99')).toBe(true);
    expect(isNewer('0.1.1', '0.1.0')).toBe(true);
    expect(isNewer('0.9.9', '0.10.0')).toBe(false);
  });

  it('does not count the same version as newer', () => {
    expect(isNewer('0.3.0', '0.3.0')).toBe(false);
  });

  it('is false when either is not x.y.z', () => {
    expect(isNewer('v0.2.0', '0.1.0')).toBe(false);
    expect(isNewer('0.2', '0.1.0')).toBe(false);
    expect(isNewer('0.2.0-beta', '0.1.0')).toBe(false);
    expect(isNewer('0.2.0', 'v0.1.0')).toBe(false);
  });
});
