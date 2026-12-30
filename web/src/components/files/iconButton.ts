// How every icon button of the files panel looks: no frame, a ground only under the pointer, and
// larger on touch. What it does is said by its `aria-label` and `data-tip`, which each one has.
import { touchPrimary } from '../../touch'

const tones = {
  plain:
    'text-muted not-disabled:not-aria-disabled:hover:bg-sunken not-disabled:not-aria-disabled:hover:text-fg',
  /** What it opens shows now. */
  open: 'bg-sunken text-fg',
  /** What it switches is on. */
  on: 'bg-accent text-accent-ink',
  /** Deletes for good. */
  danger: 'text-error not-disabled:not-aria-disabled:hover:bg-sunken',
}

export function iconButton(tone: keyof typeof tones = 'plain'): string {
  const size = touchPrimary() ? 'size-8' : 'size-7'
  return `inline-grid ${size} shrink-0 place-items-center rounded-md transition-colors duration-100 disabled:opacity-40 aria-disabled:opacity-40 ${tones[tone]}`
}

/** The line between groups of them. */
export const iconDivider = 'mx-1 h-[18px] w-px shrink-0 bg-line'
