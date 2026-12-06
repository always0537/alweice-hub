import { mount } from '@vue/test-utils'
import { expect, test } from 'vitest'
import App from './App.vue'

test('shows the title', () => {
  const wrapper = mount(App)
  expect(wrapper.get('h1').text()).toBe('Alweice Hub')
})
