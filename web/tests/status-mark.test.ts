import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import StatusMark from '../src/components/ui/StatusMark.vue'
import { STATUS_ORDER } from '../src/sessions'

describe('StatusMark', () => {
  it('seven marks', () => {
    const words = {
      waiting: 'Needs you',
      failed: 'Failed',
      done: 'Done',
      working: 'Working',
      background: 'Background tasks running',
      idle: 'Idle',
      ended: 'Ended',
    }
    expect([...STATUS_ORDER].sort()).toEqual(Object.keys(words).sort())
    for (const status of STATUS_ORDER) {
      const mark = mount(StatusMark, { props: { status } }).find('span')
      expect(mark.classes(), status).toContain(`mark-${status}`)
      expect(mark.attributes('aria-label')).toBe(words[status])
      expect(mark.attributes('data-tip')).toBe(words[status])
    }
  })
})
