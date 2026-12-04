import { expect, it } from 'vitest';
import { tooOld } from '../bin/check-node.js';

it('needs Node 24 or later', () => {
  expect(tooOld('22.14.0')).toBe(true);
  expect(tooOld('24.0.0')).toBe(false);
  expect(tooOld('25.9.0')).toBe(false);
});
