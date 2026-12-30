import { touchPrimary } from '../../touch'

const tones = {
  plain:
    'text-muted not-disabled:not-aria-disabled:hover:bg-sunken not-disabled:not-aria-disabled:hover:text-fg',
  open: 'bg-sunken text-fg',
  on: 'bg-accent text-accent-ink',
  danger: 'text-error not-disabled:not-aria-disabled:hover:bg-sunken',
}

export function iconButton(tone: keyof typeof tones = 'plain'): string {
  const size = touchPrimary() ? 'size-8' : 'size-7'
  return `inline-grid ${size} shrink-0 place-items-center rounded-md transition-colors duration-100 disabled:opacity-40 aria-disabled:opacity-40 ${tones[tone]}`
}

export const iconDivider = 'mx-1 h-[18px] w-px shrink-0 bg-line'
