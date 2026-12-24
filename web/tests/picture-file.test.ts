// Which pictures are sent as they are and which are drawn again, and how large (PRD-51 V3). Really
// opening and drawing one is a browser's: e2e/send-pictures.spec.ts.
import { describe, expect, it } from 'vitest'
import { formatOf, hasExif, MAX_BYTES, redrawSize, type PictureFormat } from '../src/pictureFile'

const bytes = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const size = (
  width: number,
  height: number,
  over: { bytes?: number; format?: PictureFormat | null; exif?: boolean } = {},
) => redrawSize({ format: 'png', width, height, bytes: 1000, exif: false, ...over })

describe('the format', () => {
  it('is told by how the content starts', () => {
    expect(formatOf(bytes('\x89PNG\r\n\x1a\n\0\0\0\r'))).toBe('png')
    expect(formatOf(bytes('\xff\xd8\xff\xe1\0\0\0\0'))).toBe('jpeg')
    expect(formatOf(bytes('GIF89a\0\0'))).toBe('gif')
    expect(formatOf(bytes('GIF87a\0\0'))).toBe('gif')
    expect(formatOf(bytes('RIFF\x10\0\0\0WEBPVP8 '))).toBe('webp')
  })
  it('of anything else is none', () => {
    expect(formatOf(bytes('RIFF\x10\0\0\0WAVEfmt '))).toBeNull()
    expect(formatOf(bytes('\0\0\0\x18ftypheic'))).toBeNull()
    expect(formatOf(bytes('<svg xmlns='))).toBeNull()
    expect(formatOf(bytes(''))).toBeNull()
  })
})

describe('Exif data of a JPEG', () => {
  const APP0 = '\xff\xe0\0\x07JFIF\0'
  const EXIF = '\xff\xe1\0\x0aExif\0\0MM'
  const PICTURE = '\xff\xda\0\x02'
  const found = (s: string) => hasExif(bytes(`\xff\xd8${s}`))

  it('is found first, after another segment and after filling', () => {
    expect(found(EXIF + PICTURE)).toBe(true)
    expect(found(APP0 + EXIF + PICTURE)).toBe(true)
    expect(found(`${APP0}\xff${EXIF}${PICTURE}`)).toBe(true)
  })
  it('is not anything that only looks like it', () => {
    expect(found(APP0 + PICTURE)).toBe(false)
    // XMP is in the same kind of segment.
    expect(found(`\xff\xe1\0\x0ahttp://n${PICTURE}`)).toBe(false)
    // Within the picture, or within another segment.
    expect(found(PICTURE + EXIF)).toBe(false)
    expect(found(`\xff\xfe\0\x0e${EXIF}${PICTURE}`)).toBe(false)
    expect(found('')).toBe(false)
    expect(found('\xff\xe0')).toBe(false)
  })
})

describe('the size to draw again at', () => {
  it('is none for a small picture agents take', () => {
    for (const format of ['png', 'jpeg', 'gif', 'webp'] as const) {
      expect(size(2000, 1500, { format, bytes: MAX_BYTES })).toBeNull()
    }
  })
  it('has its longest side cut to 2000', () => {
    expect(size(4000, 1000)).toEqual({ width: 2000, height: 500 })
    // A photo held upright, as it is seen.
    expect(size(3024, 4032, { format: 'jpeg' })).toEqual({ width: 1500, height: 2000 })
    expect(size(2001, 10)).toEqual({ width: 2000, height: 10 })
    expect(size(9000, 1)).toEqual({ width: 2000, height: 1 })
  })
  it('stays the same for one with too many bytes, or of another kind', () => {
    expect(size(1200, 800, { bytes: MAX_BYTES + 1 })).toEqual({ width: 1200, height: 800 })
    expect(size(1200, 800, { format: null })).toEqual({ width: 1200, height: 800 })
  })
  it('stays the same for a small photo with Exif data', () => {
    expect(size(600, 800, { format: 'jpeg', exif: true })).toEqual({ width: 600, height: 800 })
  })
})
