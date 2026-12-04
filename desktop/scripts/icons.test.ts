import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { OUTPUTS } from './icons.ts';

const RESOURCES = join(import.meta.dirname, '..', 'resources');
const read = (name: string) => readFileSync(join(RESOURCES, name));
const sha256 = (b: Buffer) => createHash('sha256').update(b).digest('hex');

/** The width and height of each image in an ICO */
function icoSizes(b: Buffer): number[] {
  expect(b.readUInt16LE(2)).toBe(1);
  return Array.from({ length: b.readUInt16LE(4) }, (_, i) => b.readUInt8(6 + 16 * i) || 256);
}

const pngSize = (b: Buffer) => [b.readUInt32BE(16), b.readUInt32BE(20)];

describe('the generated images', () => {
  it('are all there', () => {
    for (const name of Object.keys(OUTPUTS)) expect(existsSync(join(RESOURCES, name)), name).toBe(true);
  });

  it('replace the old concentric circles', () => {
    expect(sha256(read('icon.ico'))).not.toBe('93dcdca1855e0525ff76afea875adf5c26b20f2bde254262caabce809b04d8ad');
    expect(sha256(read('icon.png'))).not.toBe('6966fd6f63e099ec744d5f5e815ac3fa3805cbaf167f2a979e11bdb4efc7f9d5');
  });

  it('have the sizes each platform needs', () => {
    expect(icoSizes(read('icon.ico'))).toEqual([16, 24, 32, 48, 64, 128, 256]);
    expect(icoSizes(read('tray/win-color.ico'))).toEqual([16, 24, 32]);
    expect(icoSizes(read('tray/win-white.ico'))).toEqual([16, 24, 32]);
    expect(pngSize(read('icon.png'))).toEqual([1024, 1024]);
    expect(pngSize(read('tray/trayTemplate.png'))).toEqual([18, 18]);
    expect(pngSize(read('tray/trayTemplate@2x.png'))).toEqual([36, 36]);
    expect(pngSize(read('tray/linux.png'))).toEqual([32, 32]);
  });
});
