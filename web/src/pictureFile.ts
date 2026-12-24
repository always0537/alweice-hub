// Making a picture ready to be sent to an agent (PRD-51). One the agents take as it is goes as it
// is; any other the browser can open is drawn again, smaller, as a JPEG or, from a PNG that stays
// small enough, as a PNG, which keeps the text of a screenshot sharp.
//
// A JPEG with Exif data is always drawn again: it may say how the camera was held, which an agent
// may not heed, and where the photo was taken, which is nobody's business.

/** The longest side a picture is sent with, in pixels. */
export const MAX_SIDE = 2000
/** The most bytes it is sent with; the core takes a little more. */
export const MAX_BYTES = 3_500_000

/** How much of a file's start is looked at. */
const HEAD_BYTES = 64 * 1024

/** Each tried when the one before is still too large. */
const JPEG_QUALITIES = [0.9, 0.75, 0.6, 0.45, 0.3]

/** This browser cannot open the file as a picture. */
export class NotOpenable extends Error {}

export type PictureFormat = 'png' | 'jpeg' | 'gif' | 'webp'

/**
 * The format of a file that starts with `head`, by the marks the core looks at too: a file's name
 * and type can be wrong. `null` for one that agents do not take.
 */
export function formatOf(head: Uint8Array): PictureFormat | null {
  const text = String.fromCharCode(...head.slice(0, 12))
  if (text.startsWith('\x89PNG\r\n\x1a\n')) return 'png'
  if (text.startsWith('\xff\xd8\xff')) return 'jpeg'
  if (text.startsWith('GIF87a') || text.startsWith('GIF89a')) return 'gif'
  if (text.startsWith('RIFF') && text.slice(8, 12) === 'WEBP') return 'webp'
  return null
}

/** Whether the JPEG that starts with `head` has an Exif segment there. */
export function hasExif(head: Uint8Array): boolean {
  let at = 2
  while (head[at] === 0xff) {
    const marker = head[at + 1]
    if (marker === 0xff) {
      // Segments may have more of these in front.
      at++
      continue
    }
    // The picture itself starts: no more segments about it.
    if (marker === 0xda) return false
    if (marker === 0xe1 && String.fromCharCode(...head.slice(at + 4, at + 10)) === 'Exif\0\0') {
      return true
    }
    at += 2 + (((head[at + 2] ?? 0) << 8) | (head[at + 3] ?? 0))
  }
  return false
}

/**
 * The size to draw a picture again at; `null` when it is sent as it is. `width` and `height` are as
 * it is seen: a photo that says how it was held is already turned.
 */
export function redrawSize(p: {
  format: PictureFormat | null
  width: number
  height: number
  bytes: number
  exif: boolean
}): { width: number; height: number } | null {
  const longest = Math.max(p.width, p.height)
  const asItIs = p.format !== null && !p.exif
  if (asItIs && longest <= MAX_SIDE && p.bytes <= MAX_BYTES) return null
  const scale = Math.min(1, MAX_SIDE / longest)
  const scaled = (side: number) => Math.max(1, Math.round(side * scale))
  return { width: scaled(p.width), height: scaled(p.height) }
}

function encode(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob> {
  return new Promise((ok, fail) =>
    canvas.toBlob((b) => (b ? ok(b) : fail(new NotOpenable())), type, quality),
  )
}

async function redraw(
  img: HTMLImageElement,
  size: { width: number; height: number },
  format: PictureFormat | null,
): Promise<Blob> {
  const canvas = document.createElement('canvas')
  canvas.width = size.width
  canvas.height = size.height
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new NotOpenable()
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, 0, 0, size.width, size.height)
  if (format === 'png') {
    const png = await encode(canvas, 'image/png')
    if (png.size <= MAX_BYTES) return png
  }
  // A JPEG has no transparency: white goes behind what is drawn.
  ctx.globalCompositeOperation = 'destination-over'
  ctx.fillStyle = '#fff'
  ctx.fillRect(0, 0, size.width, size.height)
  let jpeg!: Blob
  for (const quality of JPEG_QUALITIES) {
    jpeg = await encode(canvas, 'image/jpeg', quality)
    if (jpeg.size <= MAX_BYTES) break
  }
  return jpeg
}

/** `file` as it is to be sent. Throws `NotOpenable` for one this browser cannot open. */
export async function preparePicture(file: File): Promise<Blob> {
  const url = URL.createObjectURL(file)
  try {
    const head = new Uint8Array(await file.slice(0, HEAD_BYTES).arrayBuffer())
    const format = formatOf(head)
    const exif = format === 'jpeg' && hasExif(head)
    // Not createImageBitmap, which opens fewer kinds (no SVG).
    const img = new Image()
    img.src = url
    await img.decode()
    const { naturalWidth: width, naturalHeight: height } = img
    if (width === 0 || height === 0) throw new NotOpenable()
    const size = redrawSize({ format, width, height, bytes: file.size, exif })
    return size === null ? file : await redraw(img, size, format)
  } catch (e) {
    throw e instanceof NotOpenable ? e : new NotOpenable()
  } finally {
    URL.revokeObjectURL(url)
  }
}
