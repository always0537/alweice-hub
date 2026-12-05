import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { testUserData } from './user-data.ts';

describe('testUserData', () => {
  const home = join('/home', 'me');

  it("keeps Electron's own folder when neither test variable is set", () => {
    expect(testUserData({}, home)).toBeNull();
    expect(testUserData({ HUB_DATA_DIR: '', HUB_SERVICE_NAME: '' }, home)).toBeNull();
  });

  it('moves it under HUB_DATA_DIR', () => {
    expect(testUserData({ HUB_DATA_DIR: join('/tmp', 'd') }, home)).toBe(join('/tmp', 'd', 'electron'));
    expect(testUserData({ HUB_DATA_DIR: join('/tmp', 'd'), HUB_SERVICE_NAME: 'alweice-hub-test-x' }, home)).toBe(join('/tmp', 'd', 'electron'));
  });

  it('moves it under the default data folder when only HUB_SERVICE_NAME is set', () => {
    expect(testUserData({ HUB_SERVICE_NAME: 'alweice-hub-test-x' }, home)).toBe(join(home, '.alweice-hub', 'electron'));
  });
});
