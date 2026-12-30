// 16×16 line icons, 1.6 stroke, currentColor (`pinFilled` is filled with it too). Constant strings
// only: they are rendered with v-html.
export const iconPaths = {
  server: '<rect x="2.5" y="2.5" width="11" height="4.5" rx="1.2"/><rect x="2.5" y="9" width="11" height="4.5" rx="1.2"/><path d="M5 4.75h.01M5 11.25h.01"/>',
  shield: '<path d="M8 1.8l5 1.9v4c0 3.1-2.1 5.4-5 6.5-2.9-1.1-5-3.4-5-6.5v-4z"/>',
  pencil: '<path d="M10.5 2.5l3 3-8 8H2.5v-3z"/><path d="M9 4l3 3"/>',
  globe: '<circle cx="8" cy="8" r="6"/><path d="M2 8h12M8 2c1.7 1.8 2.5 3.8 2.5 6S9.7 12.2 8 14c-1.7-1.8-2.5-3.8-2.5-6S6.3 3.8 8 2z"/>',
  list: '<path d="M6 4h7.5M6 8h7.5M6 12h7.5M2.5 4h.01M2.5 8h.01M2.5 12h.01"/>',
  listCheck: '<path d="M2.5 4h11M2.5 8h6M2.5 12h4"/><path d="M8.8 11.3l1.9 1.9 3.3-4"/>',
  bolt: '<path d="M9 1.8L3.5 9H8l-1 5.2L12.5 7H8z"/>',
  language: '<path d="M2 3.5h7M5.5 2v1.5M3.5 3.5c.6 2.4 2.2 4.3 4.5 5.3M7.5 3.5c-.6 2.6-2.4 4.7-5 5.8"/><path d="M8.5 14l2.5-6 2.5 6M9.3 12h3.4"/>',
  branch: '<circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="5" r="1.5"/><path d="M4.5 5v6M11.5 6.5c0 3-7 2.5-7 4.5"/>',
  play: '<path d="M5.5 3.2v9.6L13 8z"/>',
  sidebar: '<rect x="2" y="2.5" width="12" height="11" rx="1.5"/><path d="M6.5 2.5v11"/>',
  panelPlus: '<rect x="2" y="2.5" width="12" height="11" rx="1.5"/><path d="M6 2.5v11M10 6v4M8 8h4"/>',
  picture: '<rect x="2" y="3" width="12" height="10" rx="1.5"/><circle cx="5.5" cy="6.3" r="1.1"/><path d="M2.5 11.8l3.4-3 2.2 1.9 2.7-2.7 3 2.9"/>',
  plus: '<path d="M8 3v10M3 8h10"/>',
  minus: '<path d="M3 8h10"/>',
  refresh: '<path d="M13 3.5v3h-3"/><path d="M12.6 6.5A5 5 0 1 0 13 9"/>',
  fit: '<path d="M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3"/>',
  shrink: '<path d="M6 2.5V6H2.5M10 2.5V6h3.5M13.5 10H10v3.5M2.5 10H6v3.5"/>',
  chevron: '<path d="M6 4l4 4-4 4"/>',
  home: '<path d="M2.5 7.5L8 2.8l5.5 4.7"/><path d="M4 6.4v7.1h8V6.4"/><path d="M6.6 13.5V10h2.8v3.5"/>',
  folder: '<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.8l1.4 1.5h4.8A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z"/>',
  folderPlus: '<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.8l1.4 1.5h4.8A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z"/><path d="M8 6.8v4M6 8.8h4"/>',
  file: '<path d="M4 2h5l3 3v9H4z"/><path d="M9 2v3h3"/>',
  trash: '<path d="M2.5 4.5h11M6.5 4.5V3h3v1.5"/><path d="M4 4.5l.7 9h6.6l.7-9"/><path d="M6.8 7v4M9.2 7v4"/>',
  // Gone for good, told apart from `trash` by its cross.
  trashX: '<path d="M2.5 4.5h11M6 4.5V3h4v1.5M4 4.5l.6 9h6.8l.6-9"/><path d="M6.6 7.4l2.8 3M9.4 7.4l-2.8 3"/>',
  restore: '<path d="M5.5 3L2.5 6l3 3"/><path d="M2.5 6h7a4 4 0 0 1 0 8H6"/>',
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
  cut: '<circle cx="4.5" cy="12" r="1.8"/><circle cx="11.5" cy="12" r="1.8"/><path d="M5.6 10.6L11 2.5M10.4 10.6L5 2.5"/>',
  path: '<path d="M9.5 2.5l-3 11M4 5L1.8 8 4 11M12 5l2.2 3L12 11"/>',
  paste: '<path d="M5.5 3.5H4a1 1 0 0 0-1 1V13a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V4.5a1 1 0 0 0-1-1h-1.5"/><rect x="5.5" y="2" width="5" height="3" rx="1"/><path d="M5.75 8.5h4.5M5.75 11h3"/>',
  check: '<path d="M3 8.5l3.2 3.2L13 4.8"/>',
  pin: '<path d="M9.5 2L14 6.5l-1.7.6-2.4 2.4.2 2.7-1.1 1.1L2.7 7l1.1-1.1 2.7.2 2.4-2.4z"/><path d="M5.8 10.2L2.5 13.5"/>',
  pinFilled: '<path d="M9.5 2L14 6.5l-1.7.6-2.4 2.4.2 2.7-1.1 1.1L2.7 7l1.1-1.1 2.7.2 2.4-2.4z" fill="currentColor"/><path d="M5.8 10.2L2.5 13.5"/>',
  arrowDown: '<path d="M8 3v10M3.5 8.5L8 13l4.5-4.5"/>',
  arrowUp: '<path d="M8 13V3M3.5 7.5L8 3l4.5 4.5"/>',
  // Into a tray and out of it: sent to this machine, and taken from it.
  upload: '<path d="M8 10.5V2.5M4.8 5.5L8 2.5l3.2 3"/><path d="M2.5 10.5v2a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-2"/>',
  download: '<path d="M8 2.5v8M4.8 7.5L8 10.5l3.2-3"/><path d="M2.5 10.5v2a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-2"/>',
  transfer: '<path d="M2.5 5.5h10M9.8 2.8l2.7 2.7-2.7 2.7"/><path d="M13.5 10.5h-10M6.2 7.8l-2.7 2.7 2.7 2.7"/>',
  info: '<circle cx="8" cy="8" r="6"/><path d="M8 7.5v3.5M8 5.2h.01"/>',
  alert: '<circle cx="8" cy="8" r="6"/><path d="M8 4.8v3.7M8 11h.01"/>',
  settings: '<path d="M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6"/><circle cx="10" cy="4.5" r="1.5"/><circle cx="6" cy="11.5" r="1.5"/>',
  lock: '<rect x="3" y="7" width="10" height="7" rx="1.5"/><path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2M8 10v1.5"/>',
  signOut: '<path d="M6.5 2.5H4A1.5 1.5 0 0 0 2.5 4v8A1.5 1.5 0 0 0 4 13.5h2.5"/><path d="M10.5 5l3 3-3 3M13.5 8H6.5"/>',
  more: '<path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.4"/>',
  // Two arrows meeting at a line: the conversation pressed together (PRD-21).
  compact: '<path d="M8 2v4.5M5.5 4L8 6.5 10.5 4M8 14V9.5M5.5 12L8 9.5l2.5 2.5M3 8h10"/>',
  layers: '<path d="M8 2.5L14 5.5L8 8.5L2 5.5z"/><path d="M2 8.5l6 3 6-3"/><path d="M2 11.5l6 3 6-3"/>',
  screen: '<rect x="2" y="2.5" width="12" height="8.5" rx="1.2"/><path d="M8 11v2.5M5.5 13.5h5"/>',
  // A screen and a phone: the signed-in devices (PRD-27).
  devices: '<path d="M9 11H3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h8.5a1 1 0 0 1 1 1v1.5"/><path d="M4.5 13.5H9"/><rect x="11" y="7" width="3.5" height="6.5" rx=".8"/>',
  // A plug: two prongs, its body and the cord.
  plug: '<path d="M6 1.8v3.4M10 1.8v3.4"/><path d="M3.8 5.2h8.4v2.6a4.2 4.2 0 0 1-8.4 0z"/><path d="M8 12v2.2"/>',
} as const

export type IconName = keyof typeof iconPaths

export function iconSvg(name: IconName) {
  return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${iconPaths[name]}</svg>`
}
