import type { Obstacle } from '../../pulls'

export const tones: Record<Obstacle['tone'], string> = {
  bad: 'text-error',
  open: 'text-waiting',
  quiet: 'text-muted',
}
