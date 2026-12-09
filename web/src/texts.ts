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
  // Shown at the top while the live connection to the core is opened again.
  reconnecting: 'Reconnecting…',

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
  removeAgentSessions: (count: number) =>
    `Its ${count} session(s) will also be removed from the list.`,
  removeAgentRunning: (count: number) => `${count} of them are running and will be ended.`,

  // Sessions: the sidebar, the tabs and a conversation.
  sessions: 'Sessions',
  closeTab: 'Close tab',
  // The mark on a tab's Close tab button.
  closeMark: '×',
  addExisting: 'Add existing session',
  registerFirst: 'Register an agent first.',
  noSessions: 'No sessions yet.',
  untitled: 'Untitled',
  historyUnavailable: "This session's history is no longer available.",
  sessionId: 'Session ID',
  copy: 'Copy',
  copied: 'Copied',
  copyFailed: "Couldn't copy",
  toolDone: 'Done',
  toolFailed: 'Failed',
  // A running session: writing, stopping, what waits, and the agent's requests.
  send: 'Send',
  stop: 'Stop',
  stopping: 'Stopping…',
  couldntStop: (why: string) => `Couldn't stop: ${why}`,
  queued: 'Queued',
  notSent: 'Not sent',
  cancelled: 'Cancelled',
  submit: 'Submit',
  modelLabel: 'Model',
  modeLabel: 'Mode',
  couldntSwitch: (why: string) => `Couldn't switch: ${why}`,
  end: 'End',
  resume: 'Resume',
  resuming: 'Resuming…',
  couldntResume: (why: string) => `Couldn't resume: ${why}`,
  exited: (agentName: string, why: string) => `${agentName} exited: ${why}`,
  // Entries in the conversation when a turn ends early.
  interrupted: 'Interrupted.',
  turnError: (message: string) => `This turn failed: ${message}`,
  removeLiveSessionConfirm: (title: string, agentName: string) =>
    `End and remove "${title}" from Alweice Hub? The agent will be stopped. The conversation stays in ${agentName}'s own history; you can add it back later.`,
  removeSessionConfirm: (title: string, agentName: string) =>
    `Remove "${title}" from Alweice Hub? The conversation stays in ${agentName}'s own history; you can add it back later.`,

  // On a session in the sidebar while it waits for an answer.
  waiting: 'Waiting',

  // Starting a new session.
  newSession: 'New session',
  firstMessage: 'First message',
  start: 'Start',
  starting: 'Starting…',
  couldntStart: (why: string) => `Couldn't start: ${why}`,
  noAvailableAgents: 'No available agents.',

  // Adding an existing session.
  fieldAgent: 'Agent',
  fieldWorkingFolder: 'Working folder',
  workingFolderPlaceholder: 'Absolute path',
  listSessions: 'List sessions',
  listing: 'Listing…',
  added: 'Added',
  close: 'Close',
  noExisting: (agentName: string, folder: string) =>
    `No sessions found for ${agentName} in ${folder}.`,
  listFailed: (agentName: string, why: string) =>
    `Couldn't list sessions for ${agentName}: ${why}`,
} as const
