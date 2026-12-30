import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import DiffView from '../src/components/conversation/DiffView.vue'

describe('the rows of a diff', () => {
  it('a gap between the pieces', () => {
    const line = '@@ -8,6 +8,7 @@ function login()'
    const w = mount(DiffView, { props: { rows: [{ kind: 'gap', line }, { kind: 'add', line: 'x' }] } })
    const [gap, added] = w.findAll('[data-row]')
    expect(gap!.attributes('data-row')).toBe('gap')
    expect(gap!.text()).toBe(line)
    expect(gap!.classes()).toContain('text-faint')
    expect(gap!.classes()).not.toContain('bg-add')
    expect(added!.text()).toBe('+x')
    w.unmount()
  })
})
