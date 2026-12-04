import { expect, it } from 'vitest';
import { fakeState } from './fake.ts';

const state = { kind: 'foreign', core: { port: 7800, atLogin: true }, desktopVersion: '0.1.0', minApi: 1, maxApi: 1 };
const env = { ALWEICE_HUB_FAKE_STATE: JSON.stringify(state) };

it('uses the fake state during development', () => {
  expect(fakeState(false, env)).toEqual(state);
  expect(fakeState(false, {})).toBeNull();
});

it('ignores the fake state in a packaged app', () => {
  expect(fakeState(true, env)).toBeNull();
});
