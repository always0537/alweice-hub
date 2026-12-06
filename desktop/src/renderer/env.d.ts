interface Window {
  /** Exposed by the preload */
  hub: {
    onState(cb: (state: import('../hub-state.ts').HubState) => void): void;
    refresh(): void;
    update(): void;
  };
}

declare module '*.vue' {
  import type { DefineComponent } from 'vue';
  const component: DefineComponent;
  export default component;
}
