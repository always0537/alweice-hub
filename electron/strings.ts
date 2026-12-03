const en = {
  open: 'Open window',
  browser: 'Open in browser',
  quit: 'Quit desktop app (Hub keeps running)',
  stopQuit: 'Stop Hub and quit',
  missing: 'The Hub is not installed',
  missingDetail: 'Looked for it at {path}. Reinstall Alweice Agent Hub.',
  failed: 'The Hub did not start',
  failedDetail: '{output}\n\nLog: {log}',
};

const zhTW: typeof en = {
  open: '開啟視窗',
  browser: '在瀏覽器開啟',
  quit: '結束桌面程式（Hub 繼續執行）',
  stopQuit: '停止 Hub 並結束',
  missing: '找不到 Hub',
  missingDetail: '找過 {path}。請重新安裝 Alweice Agent Hub。',
  failed: 'Hub 沒有啟動',
  failedDetail: '{output}\n\n記錄檔：{log}',
};

export type Strings = typeof en;

export const stringsFor = (locale: string): Strings => (/^zh(-TW|-HK|-Hant)/i.test(locale) ? zhTW : en);

export const fill = (s: string, params: Record<string, string>) => s.replace(/\{(\w+)\}/g, (m, k: string) => params[k] ?? m);
