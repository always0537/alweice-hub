// Every text the web app shows. Error messages and hints from the core are shown as the core
// sent them.
export const texts = {
  appName: 'Alweice Hub',
  loading: 'Loading…',
  noPassword: 'Set a password first: run alweice-hub password set in a terminal.',
  passwordLabel: 'Password',
  signIn: 'Sign in',
  signOut: 'Sign out',
  signedOut: 'Signed out. Please sign in again.',
  unreachable: "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
  retry: 'Retry',
  mismatch:
    "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",
  agentsTitle: 'Agents',

  // The agent page.
  detectedClis: 'Detected CLIs',
  unknownVersion: 'unknown version',
  // Names the supported products in a fixed sentence; nothing branches on a kind.
  noCliFound: 'No supported CLI found. Install Claude Code or Antigravity CLI, then scan again.',
  noAgents: 'No agents yet. Add one to start.',
  columnName: 'Name',
  columnType: 'Type',
  columnFolder: 'Folder',
  columnStatus: 'Status',
  defaultSuffix: ' (default)',
  refresh: 'Refresh',
  addAgent: 'Add agent',
  rename: 'Rename',
  remove: 'Remove',
  save: 'Save',
  cancel: 'Cancel',
  add: 'Add',
  scanAgain: 'Scan again',
  fieldType: 'Type',
  fieldFolder: 'Folder',
  fieldName: 'Name',
  folderPlaceholder: 'Default folder',
  suggestions: 'Suggestions',
  status: {
    ok: 'Ready',
    not_signed_in: 'Not signed in',
    cli_not_found: 'CLI not found',
    dir_missing: 'Folder missing',
  },
  removeConfirm: (name: string, folder: string) =>
    `Remove "${name}"? This only removes it from Alweice Hub; files in ${folder} are not touched.`,
} as const
