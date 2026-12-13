// Telling a touch-first device (a phone or tablet) from a computer.
import { setTouchPrimary, useFakeCore } from './harness'
import { describe, expect, it } from 'vitest'
import { touchPrimary } from '../src/touch'

useFakeCore()

describe('touch primary', () => {
  it('follows the hover and pointer media query', () => {
    // A computer unless the device says otherwise.
    expect(touchPrimary()).toBe(false)
    setTouchPrimary(true)
    expect(touchPrimary()).toBe(true)
    // Read again on every call.
    setTouchPrimary(false)
    expect(touchPrimary()).toBe(false)
  })
})
