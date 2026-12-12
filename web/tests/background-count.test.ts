import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import type { BackgroundItem } from '../src/api'
import BackgroundCount from '../src/components/sidebar/BackgroundCount.vue'

const item = (id: string, kind: BackgroundItem['kind']): BackgroundItem => ({
  id,
  kind,
  description: '',
  startedAt: null,
})

describe('BackgroundCount', () => {
  it('count and detail', () => {
    const items = [item('a1', 'subagent'), item('b1', 'shell'), item('a2', 'subagent')]
    const w = mount(BackgroundCount, { props: { items } })
    const root = w.get('[data-test=background-count]')
    expect(root.element).toBe(w.element)
    expect(root.attributes('role')).toBe('img')
    expect(root.attributes('aria-label')).toBe('2 subagents · 1 shell')
    expect(root.attributes('data-tip')).toBe('2 subagents · 1 shell')
    expect(root.text()).toBe('3')
    const svgs = root.findAll('svg')
    expect(svgs).toHaveLength(1)
    expect(svgs[0]!.attributes()).toMatchObject({
      'aria-hidden': 'true',
      width: '12',
      height: '12',
    })
  })

  it('nothing when empty', () => {
    const w = mount(BackgroundCount, { props: { items: [] } })
    expect(w.find('[data-test=background-count]').exists()).toBe(false)
    expect(w.html().replace(/<!--.*?-->/g, '').trim()).toBe('')
  })
})
