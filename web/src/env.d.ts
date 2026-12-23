declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent
  export default component
}

interface Window {
  /** The main window of this window's group: itself, or the one a detached window found. */
  __hubMain?: Window
  /** A window opened for the Hub, whose page did not come yet; gone with that. */
  __hubComing?: true
  /** Only in some browsers, as `Screen.isExtended`; it asks the user, in a click. */
  getScreenDetails?: () => Promise<{ screens: readonly Screen[] }>
}

interface Screen {
  /** There is more than one. */
  isExtended?: boolean
  /** Where this screen starts, among all of them. */
  availLeft?: number
  availTop?: number
}
