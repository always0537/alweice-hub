import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import StatusMark from '../src/components/ui/StatusMark.vue'
import { STATUS_ORDER } from '../src/sessions'

const fs = (await import('node:fs' as string)) as {
  readFileSync(path: URL, encoding: 'utf8'): string
}
const here = import.meta.url
const styles = fs.readFileSync(new URL('../src/style.css', here), 'utf8')

function shapeOf(status: string): string {
  const rule = new RegExp(`\\.mark-${status}(?:,[^{]*)? \\{([^}]*)\\}`).exec(styles)
  if (rule === null) throw new Error(`no style for ${status}`)
  return rule[1]!.replace(/var\(--[\w-]+\)/g, 'color').replace(/\s+/g, ' ').trim()
}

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

  it('waiting for the lead has words and a shape of its own', () => {
    const mark = mount(StatusMark, { props: { status: 'waitingLead' } }).find('span')
    expect(mark.classes()).toContain('mark-waitingLead')
    expect(mark.attributes('aria-label')).toBe('Waiting for lead')
    expect(mark.attributes('data-tip')).toBe('Waiting for lead')
    expect(STATUS_ORDER.map(shapeOf)).not.toContain(shapeOf('waitingLead'))
  })
})
