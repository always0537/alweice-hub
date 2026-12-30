import { setTouchPrimary, useFakeCore } from './harness'
import { describe, expect, it } from 'vitest'
import { touchPrimary } from '../src/touch'

useFakeCore()

describe('touch primary', () => {
  it('follows the hover and pointer media query', () => {
    expect(touchPrimary()).toBe(false)
    setTouchPrimary(true)
    expect(touchPrimary()).toBe(true)
    setTouchPrimary(false)
    expect(touchPrimary()).toBe(false)
  })
})
