declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent
  export default component
}

interface Window {
  /** The main window of this window's group: itself, or the one a detached window found. */
  __hubMain?: Window
}
