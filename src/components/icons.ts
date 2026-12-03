// 16×16 line icons, 1.6 stroke, currentColor. Constant strings only: they are rendered with v-html.
export const iconPaths = {
  plus: '<path d="M8 3v10M3 8h10"/>',
  chevron: '<path d="M6 4l4 4-4 4"/>',
  folder: '<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.8l1.4 1.5h4.8A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z"/>',
  file: '<path d="M4 2h5l3 3v9H4z"/><path d="M9 2v3h3"/>',
  close: '<path d="M4 4l8 8M12 4l-8 8"/>',
  menu: '<path d="M2.5 4h11M2.5 8h11M2.5 12h11"/>',
  stop: '<rect x="4" y="4" width="8" height="8" rx="1.5"/>',
  send: '<path d="M8 13V3M3.5 7.5L8 3l4.5 4.5"/>',
  terminal: '<path d="M3 4.5l3 3-3 3M8 11h5"/>',
  files: '<path d="M5 2h4l3 3v7H5z"/><path d="M3 5v9h7"/>',
  sun: '<circle cx="8" cy="8" r="3"/><path d="M8 1.5v1.4M8 13.1v1.4M1.5 8h1.4M13.1 8h1.4M3.4 3.4l1 1M11.6 11.6l1 1M12.6 3.4l-1 1M4.4 11.6l-1 1"/>',
  moon: '<path d="M12.8 9.9A5.2 5.2 0 0 1 6.1 3.2a5.3 5.3 0 1 0 6.7 6.7z"/>',
  search: '<circle cx="7" cy="7" r="4.5"/><path d="M10.5 10.5L14 14"/>',
  copy: '<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 5.5V3.5A1.5 1.5 0 0 0 9 2H3.5A1.5 1.5 0 0 0 2 3.5V9a1.5 1.5 0 0 0 1.5 1.5h2"/>',
  check: '<path d="M3 8.5l3.2 3.2L13 4.8"/>',
  arrowDown: '<path d="M8 3v10M3.5 8.5L8 13l4.5-4.5"/>',
  info: '<circle cx="8" cy="8" r="6"/><path d="M8 7.5v3.5M8 5.2h.01"/>',
  settings: '<path d="M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6"/><circle cx="10" cy="4.5" r="1.5"/><circle cx="6" cy="11.5" r="1.5"/>',
  brand:'<rect x="2.2" y="2.2" width="11.6" height="11.6" rx="2.8"/><path d="M5.2 6l2 2-2 2M8.8 10h2"/>',
} as const;

export type IconName = keyof typeof iconPaths;

export function iconSvg(name: IconName) {
  return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${iconPaths[name]}</svg>`;
}
