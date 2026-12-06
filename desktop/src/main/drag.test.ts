import { describe, expect, it } from 'vitest';
import { dragRegistry, pathList } from './drag.ts';

describe('dragRegistry', () => {
  it('knows only the paths of the last drag the app started, in any order', () => {
    const r = dragRegistry();
    expect(r.isHubDrag(['/a'])).toBe(false);
    r.started(['/a', '/b']);
    expect(r.isHubDrag(['/b', '/a'])).toBe(true);
    expect(r.isHubDrag(['/a'])).toBe(false);
    expect(r.isHubDrag(['/a', '/b', '/c'])).toBe(false);
    expect(r.isHubDrag([])).toBe(false);
    r.started(['/c']);
    expect(r.isHubDrag(['/a', '/b'])).toBe(false);
    expect(r.isHubDrag(['/c'])).toBe(true);
  });
});

describe('pathList', () => {
  it('takes a non-empty list of strings only', () => {
    expect(pathList(['/a', '/b'])).toEqual(['/a', '/b']);
    expect(pathList([])).toBeNull();
    expect(pathList(['/a', 1])).toBeNull();
    expect(pathList(['/a', ''])).toBeNull();
    expect(pathList('/a')).toBeNull();
  });
});
