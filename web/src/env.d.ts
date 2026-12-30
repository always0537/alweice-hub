declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent
  export default component
}

interface Window {
  __hubMain?: Window
  __hubComing?: true
  /** Only in some browsers, as `Screen.isExtended`; it asks the user, in a click. */
  getScreenDetails?: () => Promise<{ screens: readonly Screen[] }>
}

interface Screen {
  isExtended?: boolean
  availLeft?: number
  availTop?: number
}
