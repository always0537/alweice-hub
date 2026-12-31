import { onMounted, type Ref, ref } from 'vue'
import { finishComposition } from './composing'

const ANDROID_COMPOSES = 229

export function controlOf(typed: string): string | null {
  if (typed === '?') return '\x7f'
  if (!/^[a-z@[\\\]^_]$/i.test(typed)) return null
  return String.fromCharCode(typed.toUpperCase().charCodeAt(0) & 0x1f)
}

function addedTo(before: string, now: string): string {
  const isShortened = before.startsWith(now)
  if (isShortened) return ''
  return now.startsWith(before) ? now.slice(before.length) : now
}

function stop(e: Event): void {
  e.preventDefault()
  e.stopPropagation()
}

export function useHeldCtrl(
  box: Readonly<Ref<HTMLElement | null>>,
  send: (control: string) => void,
) {
  const isHeld = ref(false)
  let composed = ''
  let putBack: (() => void) | null = null

  const isTyping = (e: Event) => isHeld.value && e.target instanceof HTMLTextAreaElement

  function isTaken(typed: string): boolean {
    isHeld.value = false
    const control = controlOf(typed)
    if (control !== null) send(control)
    return control !== null
  }

  function onKeydown(e: KeyboardEvent): void {
    const isShortcut = e.ctrlKey || e.altKey || e.metaKey
    const isComposing = e.isComposing || e.keyCode === ANDROID_COMPOSES
    const isCharacter = [...e.key].length === 1
    if (!isTyping(e) || isShortcut || isComposing || !isCharacter) return
    if (isTaken(e.key)) stop(e)
  }

  function onBeforeInput(e: InputEvent): void {
    if (!isTyping(e) || !e.data) return
    const isComposing = e.inputType === 'insertCompositionText'
    const typed = isComposing ? addedTo(composed, e.data) : e.data
    if (typed === '' || !isTaken(typed)) return
    if (e.cancelable) stop(e)
    else putBack = restorerOf(e.target as HTMLTextAreaElement)
  }

  function restorerOf(field: HTMLTextAreaElement): () => void {
    const { value, selectionStart, selectionEnd } = field
    return () => {
      finishComposition(field)
      field.value = value
      field.setSelectionRange(selectionStart, selectionEnd)
    }
  }

  function onInput(e: Event): void {
    const { inputType, data } = e as InputEvent
    if (inputType === 'insertCompositionText') composed = data ?? ''
    if (putBack === null) return
    e.stopPropagation()
    const restore = putBack
    putBack = null
    restore()
  }

  onMounted(() => {
    const el = box.value!
    el.addEventListener('keydown', onKeydown, true)
    el.addEventListener('beforeinput', onBeforeInput, true)
    el.addEventListener('input', onInput, true)
    el.addEventListener('compositionstart', (e) => (composed = e.data), true)
    el.addEventListener('compositionend', () => (composed = ''), true)
  })

  return { isHeld, toggle: () => (isHeld.value = !isHeld.value) }
}
