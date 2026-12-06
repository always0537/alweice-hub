interface Window {
  /** Exposed by the preload */
  hub: {
    onState(cb: (state: import('../hub-state.ts').HubState) => void): void;
    refresh(): void;
    update(): void;
    startFileDrag(paths: string[]): void;
    isHubDrag(paths: string[]): Promise<boolean>;
    pathForFile(file: File): string;
    /** Rejects unless the drag prototype is on */
    dragPrototype(): Promise<{ dir: string; names: string[] }>;
    dragLog(text: string): void;
  };
}

declare module '*.vue' {
  import type { DefineComponent } from 'vue';
  const component: DefineComponent;
  export default component;
}
