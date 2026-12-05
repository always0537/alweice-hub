// Generates the app and tray images in desktop/resources from the logo SVGs: npm run icons -w desktop
// The output is committed; packaging never runs this.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { Resvg } from '@resvg/resvg-js';

const RESOURCES = join(import.meta.dirname, '..', 'resources');
const LOGO = join(RESOURCES, 'logo');

type Source = 'mark' | 'small' | 'mono' | 'white';

function svg(source: Source): string {
  const text = readFileSync(join(LOGO, source === 'mark' ? 'alweice-mark.svg' : `alweice-mark-${source}.svg`), 'utf8');
  // The macOS template image is black on transparent; macOS colours it for the menu bar
  return source === 'mono' ? text.replaceAll('currentColor', '#000') : text;
}

function png(source: Source, size: number): Buffer {
  return Buffer.from(new Resvg(svg(source), { fitTo: { mode: 'width', value: size }, background: 'rgba(0,0,0,0)' }).render().asPng());
}

/** An ICO whose entries are PNGs (Windows Vista and later read these) */
export function ico(entries: { size: number; png: Buffer }[]): Buffer {
  const header = Buffer.alloc(6 + 16 * entries.length);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  let offset = header.length;
  entries.forEach((e, i) => {
    const at = 6 + 16 * i;
    // 0 means 256
    header.writeUInt8(e.size >= 256 ? 0 : e.size, at);
    header.writeUInt8(e.size >= 256 ? 0 : e.size, at + 1);
    header.writeUInt8(0, at + 2);
    header.writeUInt8(0, at + 3);
    header.writeUInt16LE(1, at + 4);
    header.writeUInt16LE(32, at + 6);
    header.writeUInt32LE(e.png.length, at + 8);
    header.writeUInt32LE(offset, at + 12);
    offset += e.png.length;
  });
  return Buffer.concat([header, ...entries.map((e) => e.png)]);
}

/** The small logo below 64 px: the main one's lines are too thin there */
const appEntry = (size: number) => ({ size, png: png(size >= 64 ? 'mark' : 'small', size) });

export const OUTPUTS: Record<string, () => Buffer> = {
  'icon.ico': () => ico([16, 24, 32, 48, 64, 128, 256].map(appEntry)),
  'icon.png': () => png('mark', 1024),
  'tray/win-color.ico': () => ico([16, 24, 32].map((size) => ({ size, png: png('small', size) }))),
  'tray/win-white.ico': () => ico([16, 24, 32].map((size) => ({ size, png: png('white', size) }))),
  'tray/trayTemplate.png': () => png('mono', 18),
  'tray/trayTemplate@2x.png': () => png('mono', 36),
  'tray/linux.png': () => png('small', 32),
};

if (process.argv[1] === import.meta.filename) {
  mkdirSync(join(RESOURCES, 'tray'), { recursive: true });
  for (const [name, make] of Object.entries(OUTPUTS)) {
    writeFileSync(join(RESOURCES, name), make());
    console.log(`resources/${name}`);
  }
}
