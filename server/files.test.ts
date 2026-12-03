import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { IMAGE_MAX, listFolder, readFileView, readImage, resolveAbsolute, TEXT_MAX } from './files.ts';
import { localHost } from './host/local.ts';
import type { HostOps } from './host/types.ts';

let root: string;
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'files-test-'));
});
afterEach(() => rm(root, { recursive: true, force: true }));

const rejects = (p: Promise<unknown>, status: number, key: string) => expect(p).rejects.toMatchObject({ status, msg: { key } });

describe('resolveAbsolute', () => {
  it('expands ~ and keeps absolute paths', () => {
    expect(resolveAbsolute(localHost, '~')).toBe(homedir());
    expect(resolveAbsolute(localHost, root)).toBe(root);
  });

  it('refuses a missing, empty or broken path', () => {
    for (const bad of [null, undefined, '', '  ', 42, 'a\0b']) {
      expect(() => resolveAbsolute(localHost, bad), String(bad)).toThrow(expect.objectContaining({ status: 400 }));
    }
  });
});

describe('listFolder', () => {
  it('lists folders first, then files by natural name order, without .git or node_modules', async () => {
    await mkdir(join(root, '.git'));
    await mkdir(join(root, 'node_modules'));
    await mkdir(join(root, 'src'));
    await writeFile(join(root, 'file10.txt'), 'x');
    await writeFile(join(root, 'file2.txt'), 'xy');
    await writeFile(join(root, '.env'), 'k=v');
    const list = await listFolder(localHost, root);
    expect(list.map((e) => [e.name, e.path, e.dir])).toEqual([
      ['src', join(root, 'src'), true],
      ['.env', join(root, '.env'), false],
      ['file2.txt', join(root, 'file2.txt'), false],
      ['file10.txt', join(root, 'file10.txt'), false],
    ]);
    expect(list.find((e) => e.name === 'file2.txt')?.size).toBe(2);
  });

  it('says what is wrong with the path', async () => {
    await writeFile(join(root, 'a.txt'), '');
    await rejects(listFolder(localHost, join(root, 'missing')), 404, 'error.fileNotFound');
    await rejects(listFolder(localHost, join(root, 'a.txt')), 400, 'error.notAFolder');
    await rejects(listFolder(localHost, ''), 400, 'error.badPath');
  });
});

describe('readFileView', () => {
  it('reads text', async () => {
    await writeFile(join(root, 'a.md'), '# Title\n');
    expect(await readFileView(localHost, join(root, 'a.md'))).toMatchObject({ kind: 'text', path: join(root, 'a.md'), text: '# Title\n', truncated: false, size: 8 });
  });

  it('cuts a long file at the last whole line', async () => {
    const line = 'x'.repeat(99) + '\n';
    await writeFile(join(root, 'big.log'), line.repeat(Math.ceil(TEXT_MAX / line.length) + 5));
    const view = await readFileView(localHost, join(root, 'big.log'));
    expect(view).toMatchObject({ kind: 'text', truncated: true });
    if (view.kind !== 'text') return;
    expect(view.text.length).toBeLessThanOrEqual(TEXT_MAX);
    expect(view.text.endsWith('\n')).toBe(true);
  });

  it('recognises binary files and images', async () => {
    await writeFile(join(root, 'a.bin'), Buffer.from([1, 2, 0, 3]));
    await writeFile(join(root, 'a.PNG'), Buffer.from([0x89, 0x50, 0x4e, 0x47]));
    expect(await readFileView(localHost, join(root, 'a.bin'))).toMatchObject({ kind: 'binary', size: 4 });
    expect(await readFileView(localHost, join(root, 'a.PNG'))).toMatchObject({ kind: 'image', mime: 'image/png' });
  });

  it('does not offer an image over the limit', async () => {
    const huge: HostOps = { ...localHost, stat: async () => ({ name: 'x.png', dir: false, size: IMAGE_MAX + 1, mtime: 0 }) };
    expect(await readFileView(huge, join(root, 'x.png'))).toMatchObject({ kind: 'tooLarge', limit: IMAGE_MAX });
  });

  it('refuses folders and missing files', async () => {
    await rejects(readFileView(localHost, root), 400, 'error.notAFile');
    await rejects(readFileView(localHost, join(root, 'nope.txt')), 404, 'error.fileNotFound');
  });
});

describe('readImage', () => {
  it('returns the bytes and type of an image only', async () => {
    await writeFile(join(root, 'a.svg'), '<svg/>');
    await writeFile(join(root, 'a.txt'), 'hi');
    const img = await readImage(localHost, join(root, 'a.svg'));
    expect(img.mime).toBe('image/svg+xml');
    expect(Buffer.from(img.data).toString()).toBe('<svg/>');
    await rejects(readImage(localHost, join(root, 'a.txt')), 400, 'error.notAnImage');
  });
});
