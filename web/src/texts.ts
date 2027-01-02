import type { BackgroundKind, CompactionTrigger, MachineState, MachineView, MachineWarning } from './api'
import type { Summary, SummaryKind } from './components/conversation/turns'

const counted = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`

const backgroundWords: [BackgroundKind, string, string][] = [
  ['subagent', 'subagent', 'subagents'],
  ['shell', 'shell', 'shells'],
  ['monitor', 'monitor', 'monitors'],
  ['scheduled', 'scheduled', 'scheduled'],
]

const backgroundKind: Record<BackgroundKind, string> = {
  subagent: 'subagent',
  shell: 'shell',
  monitor: 'monitor',
  scheduled: 'scheduled',
}

const summaryWords: [SummaryKind, string, string][] = [
  ['edits', 'edit', 'edits'],
  ['deletions', 'deletion', 'deletions'],
  ['moves', 'move', 'moves'],
  ['commands', 'command', 'commands'],
  ['reads', 'read', 'reads'],
  ['searches', 'search', 'searches'],
  ['webSearches', 'web search', 'web searches'],
  ['fetches', 'fetch', 'fetches'],
  ['agents', 'agent', 'agents'],
  ['skills', 'skill', 'skills'],
  ['taskUpdates', 'task update', 'task updates'],
  ['tools', 'tool', 'tools'],
]

const inWords = (words: string[]) =>
  words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words.at(-1)}`

const withCount = (what: string, n: number | null) => (n === null ? what : `${what} (${n})`)

const WEEKDAY_NAMES = [
  'Sunday',
  'Monday',
  'Tuesday',
  'Wednesday',
  'Thursday',
  'Friday',
  'Saturday',
]

export const texts = {
  appName: 'Alweice Hub',
  loading: 'Loading…',
  noPassword: 'Set a password first: run alweice-hub password set in a terminal.',
  passwordLabel: 'Password',
  signIn: 'Sign in',
  signOut: 'Sign out',
  signedOut: 'Signed out. Please sign in again.',
  tooManyWrongPasswords: "Too many wrong passwords. You've been signed out.",

  lockNow: 'Lock now',
  lockedTitle: 'Alweice Hub is locked',
  usePasswordInstead: 'Use password instead',
  unlock: 'Unlock',
  lockUnreachable: "Can't reach the Hub. Retrying…",
  passkeyPromptTitle: 'Unlock with fingerprint or face next time?',
  passkeySetUp: 'Set up',
  passkeyNotNow: 'Not now',
  passkeyPasswordTitle: 'Enter your password to set up fingerprint unlock',
  passkeySetupFailed: "Couldn't set up fingerprint unlock. Try again.",
  passkeyCheckFailed: "Couldn't verify it's you. Try again or use your password.",
  settings: 'Settings',
  agents: 'Agents',
  theme: 'Theme',
  themeName: { monokai: 'Dark', light: 'Light' },
  notifications: 'Notifications',
  fingerprintUnlock: 'Fingerprint unlock',
  services: 'Services',
  aboutServices: 'About services',
  servicesWhen:
    'New tools reach a conversation when you start it, resume it or type /reload in it. Turning a tool off works at once.',
  servicesScope:
    'This only covers the tools the Hub gives your agents. Programs on your computer, such as jira-cli, are not affected.',
  servicesPerProject:
    'Turn a service on or off for each agent here, for all projects or for one. The settings of its tools are the same everywhere.',
  servicesOffline: (machine: string) =>
    `${machine} is offline. Connect it to choose which of its agents can use the services.`,
  servicesOutdated: (machine: string) =>
    `Update the Hub on ${machine} to choose which of its agents can use the services.`,
  couldntLoadServiceAgents: (machine: string, why: string) =>
    `Couldn't load the agents of ${machine}: ${why}`,
  serviceAgents: (service: string) => `Agents that can use ${service}`,
  connectInAllProjects: 'Not connected. Choose All projects to connect it.',
  signInInAllProjects: 'Choose All projects to sign in again.',
  loadingServices: 'Loading services…',
  couldntLoadServices: (why: string) => `Couldn't load services: ${why}`,
  hubUnreachable: "Can't reach the Hub. Check that it is running, then try again.",
  serviceConnected: 'Connected',
  signedInAs: (account: string) => `Signed in as ${account}`,
  serviceSites: (sites: string[]) => `Access to ${sites.join(', ')}`,
  connectService: 'Connect',
  clientId: 'Client ID',
  clientSecret: 'Client secret',
  clientSecretSaved: 'Saved',
  disconnectService: 'Disconnect',
  signInAgain: 'Sign in again',
  signingInToService: 'Signing in…',
  serviceAddressRefused: (service: string, origin: string) =>
    `If ${service} says this address is not allowed, open the Hub with localhost on the computer it runs on and connect there. Or ask your ${service} admin to allow ${origin}.`,
  serviceTools: (n: number) => withCount('Tools', n),
  toolGroup: { read: 'Read', write: 'Write' },
  allTools: { read: 'All read tools', write: 'All write tools' },
  toolSetting: { off: 'Off', ask: 'Ask first', allow: 'Allow' },
  couldntUpdateTools: (why: string, since: string | null) =>
    `Couldn't update the tools: ${why}${since === null ? '' : ` These are from ${since}.`}`,
  toolUnusable: {
    badName:
      "Agents can't use this tool: its name is too long or has characters they don't take.",
    sameName: "Agents can't use this tool: another one has the same name.",
  },
  devices: 'Devices',
  thisDevice: 'This device',
  licenses: 'Licenses',
  licensesOfHub: 'Alweice Hub',
  licensesOfWebApp: 'Web app',
  deviceState: { in_use: 'In use', locked: 'Locked' },
  lastUsed: (when: string) => `Last used ${when}`,
  lastUsedNever: 'Last used: no record yet',
  fingerprintOn: 'Fingerprint on',
  fingerprintOff: 'Fingerprint off',
  loadingDevices: 'Loading devices…',
  devicesLoadFailed: "Couldn't load devices. Try again.",
  removeDeviceConfirm: (name: string) => `Remove "${name}"? It will be signed out.`,
  removeDeviceFailed: (name: string) => `Couldn't remove "${name}". Try again.`,
  deviceAlreadySignedOut: (name: string) => `"${name}" is already signed out.`,
  renameDeviceFailed: "Couldn't rename this device. Try again.",
  setUpFingerprint: 'Set up fingerprint',
  passkeyNeedsHttps: 'Fingerprint unlock needs an HTTPS address.',
  passkeyUseLocalhost: (port: string) =>
    `Fingerprint unlock works at http://localhost${port ? ':' + port : ''}. Open the Hub there to set it up.`,
  passkeyNeedsHostname: 'Fingerprint unlock needs a web address with a name, not an IP address.',
  machines: 'Machines',
  noMachines: 'No other machines added yet.',
  addMachine: 'Add machine',
  machineTargetLabel: 'SSH host',
  machineTargetHint: 'A Host from your SSH config, or user@host[:port]',
  next: 'Next',
  confirmFingerprint: "Check that this is your machine's host key:",
  addMachineConfirm: 'Add',
  tryAgain: 'Try again',
  showLog: 'Show log',
  machineState: {
    connected: 'Connected',
    connecting: 'Connecting…',
    offline: 'Offline',
  } satisfies Record<MachineState, string>,
  machineReason: {
    unreachable: "Can't reach it",
    timeout: "It didn't answer in time",
    auth_failed: 'Sign-in failed',
    host_key_changed: 'Host key changed',
    host_key_unknown: "The jump host's key isn't trusted",
    hub_missing: 'Alweice Hub is missing',
    start_failed: "Alweice Hub didn't start",
    ssh_missing: 'No ssh on this computer',
    disconnected: 'Disconnected',
    unofficial: "Alweice Hub on it isn't an official release",
  } as Record<string, string | undefined>,
  machineOs: { linux: 'Linux', windows: 'Windows' } satisfies Record<MachineView['os'], string>,
  machineWarning: (w: MachineWarning): string | null => {
    switch (w.kind) {
      case 'linger':
        return `If this computer disconnects, the machine's Alweice Hub and conversations stop. To keep them running, run: sudo loginctl enable-linger ${w.user}`
      case 'session_bound':
        return "If this computer disconnects, the machine's Alweice Hub and conversations stop: it runs inside this computer's SSH session."
      case 'unofficial':
        return "Alweice Hub on this machine isn't an official release. You chose to connect anyway."
      case 'unchecked':
        return "Couldn't check whether Alweice Hub on this machine is an official release. Reconnect to try again."
      default:
        return null
    }
  },
  reconnect: 'Reconnect',
  enterPassword: 'Enter password again',
  enterPasswordFor: (who: string) => `Password for ${who}`,
  passwordUsedOnce: "Used once to put this Hub's key on the machine. It isn't saved.",
  redeploy: 'Redeploy',
  checkHostKey: 'Check the new host key',
  hostKeyChangedWarning:
    "This machine's host key changed. Someone may be pretending to be it. Accept the new key only if you know why it changed.",
  acceptHostKey: 'Accept the new key',
  checkingMachine: 'Checking…',
  trustBuild: 'Connect anyway',
  connectionScript: 'Connection script',
  connectionScriptExample: {
    windows: 'powershell -NoProfile -ExecutionPolicy Bypass -File "C:\\scripts\\vpn.ps1"',
    linux: 'sh /home/me/vpn.sh',
  },
  connectionScriptHelp:
    "Runs on this computer when a schedule, an agent or Reconnect needs this machine and it can't be reached. Then Alweice Hub connects again. One program with its arguments; no shell reads it. It starts in your home folder, gets the variables of this computer's default agent, and may take 2 minutes. Empty: no script. Saving doesn't run it: press Reconnect to try it.",
  connectionScriptRunning: 'Running its connection script…',
  connectionScriptFailed: (error: string | undefined) =>
    error ? `Its connection script failed: ${error}` : 'Its connection script failed.',
  trustBuildWarning:
    "The Alweice Hub program running on this machine isn't an official release. It may be damaged, or someone may have replaced it. Connect only if you put it there yourself; otherwise install Alweice Hub on that machine again.",
  removeMachineConfirm: (name: string) =>
    `Remove "${name}"? Alweice Hub on it keeps running and is not uninstalled.`,
  removeMachineUnsaved: (files: number) =>
    `Unsaved text in ${files} ${files === 1 ? 'file' : 'files'} on this machine will be deleted.`,
  addStep: {
    connect: 'Connect',
    system: 'Check the system',
    install: 'Install Alweice Hub',
    hub: 'Connect to Alweice Hub',
  },
  plugins: 'Plugins',
  thisComputer: 'this computer',
  loadingPlugins: 'Loading plugins…',
  noMarketplaces: 'No marketplaces yet. Add one to see its plugins.',
  pluginsOffline: (machine: string) => `${machine} is offline. Reconnect it in Machines.`,
  pluginsOutdated: (machine: string, version: string) =>
    `${machine} runs Hub ${version}. Update it in Machines to manage its plugins.`,
  searchPlugins: 'Search plugins',
  noPluginsMatch: (query: string) => `No plugins match "${query}".`,
  installedPlugins: (n: number | null) => withCount('Installed', n),
  notInstalledPlugins: (n: number | null) => withCount('Not installed', n),
  outsidePlugins: (n: number | null) => withCount('Outside', n),
  outsideAgent: (agent: string, n: number | null) => withCount(agent, n),
  noPluginsInstalled: 'No plugins are installed.',
  everyPluginInstalled: 'Every plugin is installed.',
  unknownMarketplace: 'Unknown marketplace',
  marketplaces: (n: number | null) => withCount('Marketplaces', n),
  marketplaceProblem: 'Problem',
  addMarketplace: 'Add a marketplace',
  marketplacePlaceholder: 'owner/repo or Git address',
  pluginsTrust: 'Only install plugins you trust. They can run programs on this machine.',
  pluginsWhen:
    'Changes apply to conversations you start or resume after this. Running ones may change or lose a plugin that is updated or turned off.',
  autoUpdate: 'Auto-update',
  autoUpdateOutdated: (machine: string) =>
    `Update the Hub on ${machine} in Machines to use auto-update.`,
  checkingForUpdates: 'Checking for updates…',
  checkedForUpdates: (when: string) => `Checked ${when}`,
  couldntCheckForUpdates: (why: string) => `Couldn't check for updates: ${why}`,
  updateAvailable: 'Update available',
  updateAvailableFromTo: (from: string, to: string) => `Update available: ${from} → ${to}`,
  updatePlugin: 'Update',
  updateAllPlugins: (n: number) => `Update all (${n})`,
  newerAddsMcpServers: (n: number) =>
    `The new version adds ${counted(n, 'MCP server', 'MCP servers')}.`,
  pluginInUse: 'Some of its files are in use. End the conversations that use it, then try again.',
  couldntUpdatePlugin: (why: string) => `Couldn't update it: ${why}`,
  moveToHub: 'Move to Hub',
  cantMove: "Can't move",
  movePluginConfirm: (name: string) => `Move "${name}" to the Hub?`,
  movePlugin: 'Move',
  movesTo: (agent: string, version: string) => `${agent}: ${version}`,
  movesFromTo: (agent: string, from: string, to: string) => `${agent}: ${from} → ${to}`,
  movePluginExplained:
    'The Hub installs its own copy, then removes yours. Settings a project has for your copy stop working.',
  savedDataStays:
    "Data your copy saved stays on disk, but the Hub's copy starts without it.",
  unknownSource: (agent: string) => `${agent} doesn't say where its copy came from.`,
  usesTheOneFrom: (marketplace: string) => `The Hub uses the one from ${marketplace}.`,
  otherCopyStays: (marketplace: string) => `Your copy from ${marketplace} stays.`,
  moveNotChecked:
    "Not checked yet. The Hub downloads and checks it first, and moves nothing if it can't be installed.",
  couldntMovePlugin: (agent: string, why: string) => `Couldn't move it in ${agent}: ${why}`,
  alsoInstalls: (agent: string, version: string | null) =>
    `${agent}: installs ${version ?? 'it'}, on`,
  onlyThisProject: 'Only this project',
  alsoInstallsOff: (agent: string, version: string | null) =>
    `${agent}: installs ${version ?? 'it'}, off`,
  moveProjectPlugin: (isInHub: boolean, isOn: boolean) => {
    if (isInHub) {
      return isOn
        ? 'The Hub turns its copy on in this project, then removes yours.'
        : 'The Hub removes your copy. Its own stays as it is.'
    }
    return isOn
      ? 'The Hub installs its own copy, turns it on only in this project, then removes yours.'
      : 'The Hub installs its own copy, turned off, then removes yours.'
  },
  pluginsPerProject:
    'A project can have its own setting: choose the project above the tabs, or type /plugins in a conversation.',
  pluginsPerProjectTyped: 'A project can have its own setting: type /plugins in a conversation.',
  pluginsProject: 'Project',
  allProjects: 'All projects',
  setForProject: (kind: string) => `${kind}, set for this project`,
  setForThisProject: (kinds: string[]) => `Set for this project: ${kinds.join(', ')}`,
  withoutSetting: (agents: { name: string; isOn: boolean | null }[]) => {
    const each = agents.map(
      ({ name, isOn }) => `${name} is ${isOn === null ? 'not known' : isOn ? 'on' : 'off'}`,
    )
    return `Without a setting here: ${each.join(', ')}.`
  },
  pluginBeingRemoved: 'This plugin is being removed.',
  projectProblems: 'Problems in this project',
  projectProblemsHere: 'Conversations from the Hub still use what you set here.',
  projectProblem: (code: string): string => {
    switch (code) {
      case 'tracked':
        return "Its settings file here is shared in Git, so the Hub doesn't change it. In the terminal, the team's settings are used."
      case 'untrusted':
        return "It ignores this project's settings until you trust the folder in it. Until then, the terminal uses the settings for all projects."
      case 'link':
        return "Its settings folder here is a link, so the Hub doesn't write to it. The terminal may use other settings."
      case 'unreadable':
        return "The Hub can't read its settings file here, so it doesn't change it. The terminal may use other settings."
      case 'same_name':
        return 'It has another plugin with the same name, so the Hub leaves that one alone in the terminal.'
      case 'busy':
        return 'Its settings file here keeps changing. The Hub tries again in a minute.'
      case 'missing':
        return "The project's folder is not there."
      case 'account_folder':
        return "This folder holds its own settings for all projects, so the Hub doesn't write project settings here."
      default:
        return "The Hub couldn't write its settings file here. The reason is in logs/core.log."
    }
  },
  pluginSkills: (n: number) => counted(n, 'skill', 'skills'),
  pluginMcpServers: (n: number) => counted(n, 'MCP server', 'MCP servers'),
  pluginClaudeOnly: 'Some skills use Claude-only text and may not fully work in other agents.',
  pluginMcpSignIn: 'Its MCP server may ask you to sign in inside the agent.',
  installPlugin: 'Install',
  showMore: 'Show more',
  showLess: 'Show less',
  cantInstall: "Can't install",
  pluginNotChecked: 'Not checked yet. The Hub downloads and checks it first.',
  cantInstallNewer: (why: string) => `A newer version can't be installed: ${why}`,
  pluginExtras: (extras: string[]) => {
    const others = extras.filter((extra) => extra !== 'shared files')
    return others.length === 0
      ? 'its skills share files outside their folders.'
      : `it also has ${inWords(others)}.`
  },
  pluginNeedsSettings: 'it needs settings.',
  pluginNeedsPlugins: 'it needs other plugins.',
  pluginEmpty: 'it has no skills or MCP servers.',
  pluginSource: "this source type isn't supported.",
  pluginUnreadable: "couldn't read this plugin.",
  pluginSameName: (name: string) => `Another plugin named "${name}" is installed.`,
  cantHave: {
    extras: (extras: string[]) => {
      const others = extras.filter((extra) => extra !== 'shared files')
      return others.length === 0
        ? "Its skills share files outside their folders, which the Hub can't install."
        : `It also has ${inWords(others)}, which the Hub can't install.`
    },
    settings: "It needs settings, which the Hub can't ask for.",
    dependencies: "It needs other plugins, which the Hub can't install with it.",
    empty: 'It has no skills or MCP servers.',
    source: "Its marketplace keeps it in a place the Hub can't download from.",
    unreadable: "The Hub couldn't read this plugin in its marketplace.",
    sameName: (name: string) => `Another plugin named "${name}" is installed from the Hub.`,
    noMarketplace: (marketplace: string) =>
      `Its marketplace, ${marketplace}, is not in the Hub. Add it in Marketplaces first.`,
    notOffered: (marketplace: string) => `${marketplace} in the Hub doesn't have this plugin.`,
    unknownSource: (agent: string) =>
      `${agent} doesn't say where it came from, and no marketplace in the Hub has it.`,
    otherHub: 'Installed by another Alweice Hub.',
    leftover: (agent: string) => `This is an old copy from this Hub. Remove it in ${agent}.`,
    tracked: "It is set in a file the team shares in Git, so the Hub doesn't change it.",
    agentFolder: "It is a folder of this project (.agents/plugins), so the Hub doesn't change it.",
    ownCopy: (agent: string) =>
      `${agent} has its own copy for all projects. Move that one to the Hub first.`,
    link: "This project's settings folder is a link, so the Hub doesn't write to it.",
    projectUnreadable: "The Hub can't read this project's settings file.",
    busy: "This project's settings file keeps changing. Try again in a minute.",
    missing: "The project's folder is not there.",
    accountFolder: (agent: string) =>
      `This folder holds ${agent}'s own settings for all projects.`,
    failed: "The Hub can't write this project's settings file.",
    other: "The Hub can't move this plugin.",
  },
  hasOwnCopy: (agent: string) => `${agent} has its own copy`,
  everyAgentHasOwnCopy: 'Every agent has its own copy. Move one of them to the Hub instead.',
  noAgentCanUse: 'None of your agents can use this plugin now.',
  pluginsNeedAgent: 'Add an agent in Agent settings first.',
  pluginAgents: (name: string) => `${name} in your agents`,
  ofAgent: (agent: string, what: string) => `${agent}: ${what}`,
  pluginOutside: 'Installed outside the Hub',
  pluginOn: 'On',
  pluginOff: 'Off',
  pluginCantUse: (agent: string) => `${agent} can't use this plugin's MCP server.`,
  pluginAgentUnavailable: (agent: string, why: string | null) =>
    why ? `${agent} isn't available: ${why}` : `${agent} isn't available.`,
  pluginNotKnown: (agent: string) => `The Hub doesn't know this yet for ${agent}.`,
  aboutPlugin: (name: string) => `About ${name}`,
  aboutPlugins: 'About plugins',
  askingOutside: (agent: string) => `Asking ${agent} for its plugins…`,
  noOutsidePlugins: (agent: string) => `${agent} has no plugins outside the Hub.`,
  couldntReadOutside: (agent: string, why: string) => `Couldn't read ${agent}'s plugins: ${why}`,
  pluginJob: {
    waiting: 'Waiting…',
    downloading: 'Downloading…',
    installing: 'Installing…',
    updating: 'Updating…',
    moving: 'Moving…',
    removing: 'Removing…',
  },
  pluginDownloadFailed: (machine: string) =>
    `Couldn't download it. Check the address, and that Git on ${machine} can read this repository.`,
  notAMarketplace: 'This repository has no .claude-plugin/marketplace.json.',
  badMarketplace: (why: string) => `Couldn't read its marketplace.json. ${why}`,
  marketplaceAlreadyAdded: 'This marketplace is already added.',
  marketplaceHasSecret: (machine: string) =>
    `Remove the password or token from the address. Sign in to Git on ${machine} instead.`,
  marketplaceBadUrl: 'Enter a Git address or a GitHub owner/repo.',
  marketplaceAddFailed: (url: string, why: string) => `${url}: ${why}`,
  marketplaceBusy: 'This marketplace is busy. Try again in a moment.',
  marketplaceHasPlugins: (names: string) => `Remove these plugins first: ${names}`,
  removeMarketplaceConfirm: (name: string, machine: string) => `Remove "${name}" from ${machine}?`,
  gitNotInstalled: (machine: string) => `Git isn't installed on ${machine}.`,
  couldntInstallIn: (agent: string, why: string) => `Couldn't install it in ${agent}: ${why}`,
  pluginChangeFailed: (agent: string, why: string) => `Couldn't change ${agent}: ${why}`,
  removePluginNamed: (name: string) => `Remove ${name}`,
  couldntRemoveEverywhere: (why: string | null) =>
    `Couldn't remove it from every agent.${why ? ` ${why}` : ''}`,
  removePluginConfirm: (name: string, machine: string) =>
    `Remove "${name}" from every agent on ${machine}?`,
  pluginTimedOut: 'It took longer than 5 minutes. Try again.',
  projectPlugins: 'Project plugins',
  projectPluginsScope: 'Only for conversations in Alweice Hub. Nothing is written to the project.',
  projectPluginsScopeTerminal:
    'For this project only, in conversations from the Hub and in the terminal.',
  projectPluginsOutside: "Plugins installed outside the Hub aren't shown here.",
  noProjectPlugins: (machine: string) => `No plugins are installed from the Hub on ${machine}.`,
  openPlugins: 'Open Plugins',
  projectUnknown: (why: string) =>
    `Couldn't tell which project this folder belongs to: ${why}`,
  projectPluginDefault: 'Default',
  projectPluginSet: 'Set for this project',
  projectPluginUseDefault: 'Use default',
  restartToUse: 'Restart this conversation to use the change.',
  restartConversation: 'Restart conversation',
  restarting: 'Restarting…',
  couldntRestart: (why: string) => `Couldn't restart: ${why}`,
  couldntKeepMode: (mode: string, why: string) =>
    `Restarted, but couldn't set the mode back to ${mode}: ${why}`,
  couldntKeepModel: (model: string, why: string) =>
    `Restarted, but couldn't set the model back to ${model}: ${why}`,
  couldntKeepEffort: (effort: string, why: string) =>
    `Restarted, but couldn't set the effort back to ${effort}: ${why}`,
  notOfferedNow: "The agent doesn't offer it any more.",
  restartBlock: {
    question: "Answer the agent's question first.",
    working: 'Wait until the agent has finished.',
    queued: 'Messages are still waiting to be sent.',
    background: 'Stop the background tasks first.',
    unsaid: 'Send a message first.',
  },
  cantReloadNow: "This conversation can't be reloaded now.",
  removeTextAfterReload: 'Remove the text after /reload.',
  projectPluginNotSaved: (why: string) => `Couldn't save: ${why}`,
  projectPluginExcluded: "This project's .agents/plugins.json turns it off.",
  projectPluginUnreadable:
    "Couldn't read this plugin. Remove it in Plugins and install it again.",
  projectPluginNotInstalled: 'Not installed in this agent yet. Turn it on in Plugins first.',
  projectPluginOffInAgent:
    'Turned off inside this agent. Turn it off and on in Plugins to reset it.',

  localMachine: 'This computer',
  machineIncompatible: (local: string, remote: string) =>
    `Version doesn't match: this Hub ${local}, the machine ${remote}`,
  noReadyAgentOnMachine:
    'No agent is ready on this machine. Install an agent CLI on it, then register it here and sign in.',
  registerAgent: 'Register agent',
  collapseMachine: (name: string) => `Collapse ${name}`,
  expandMachine: (name: string) => `Expand ${name}`,
  newConversationOn: (name: string) => `New conversation on ${name}`,
  conversationGone: 'That conversation no longer exists.',
  unreachable: "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
  proxySignIn: 'Your sign-in to the site in front of Alweice Hub expired. Reload to sign in again.',
  reload: 'Reload',
  machineUnreachable: "Can't reach this machine.",
  machineOfflineComposer: 'This machine is offline.',
  machineOfflineConversation:
    "This machine is offline. You'll see this conversation once it's connected again.",
  machineIncompatibleComposer: "This machine's Alweice Hub version doesn't match this one.",
  noVersion: '—',
  newVersion: (v: string) => `New version ${v}`,
  update: 'Update',
  updateAll: 'Update all',
  updateLocal: 'Update this computer',
  remoteNewer: 'Newer than this computer',
  machineUpdating: 'Updating…',
  machineUpdatingComposer: 'This machine is updating.',
  updateFailed: 'Update failed',
  updateCanceled: 'Update canceled',
  waitingToStop: (n: number, version: string) =>
    `Waiting for ${counted(n, 'conversation', 'conversations')} to stop before updating to ${version}`,
  waitingForMachine: (name: string) => `Waiting for ${name} to finish updating`,
  waitingToUpdate: 'Waiting to update',
  updateNow: 'Update now',
  backgroundTasks: (n: number) => counted(n, 'background task', 'background tasks'),
  localUpdateFailed: "Couldn't update this computer",
  upToDate: 'Already up to date',
  upToDateStillIncompatible:
    "Already on the latest release, but its version still doesn't match this one.",
  updatedTo: (v: string) => `Updated to ${v}`,
  localUpdatedTo: (v: string) => `This computer was updated to ${v}`,
  localUpdatedToast: (v: string) => `This computer was updated to ${v}`,
  updateRunning: 'An update is running. Wait for it to finish.',
  updateMachineOffline: 'This machine is offline.',
  nothingToUpdate: 'Nothing to update.',
  waitForRemoteUpdates: 'Wait until the machines that are updating finish.',
  waitForLocalUpdate: 'Wait until this computer finishes updating.',
  updateConfirmTitle: 'Update Alweice Hub',
  updateRestarts: (name: string) => `Alweice Hub on ${name} restarts.`,
  localRestarts: 'This page loses its connection until Alweice Hub on this computer is back.',
  localFirst: (v: string) => `This computer is updated to ${v} first.`,
  workingConversations: (n: number) =>
    n === 1
      ? '1 conversation is working. The Hub asks it to stop first, and it continues after the update.'
      : `${n} conversations are working. The Hub asks them to stop first, and they continue after the update.`,
  runningConversations: (n: number) =>
    `${n} ${n === 1 ? 'conversation is' : 'conversations are'} running; the update ends ${n === 1 ? 'it' : 'them'}.`,
  busyTerminals: (n: number) =>
    n === 1
      ? '1 terminal is running a command; the update ends it.'
      : `${n} terminals are running commands; the update ends them.`,
  updateEndsTerminals: "The update ends these terminals; it doesn't wait for them.",
  transfersPause: (n: number) =>
    n === 1
      ? '1 transfer will pause and continue after the update.'
      : `${n} transfers will pause and continue after the update.`,
  localUpdating: 'Updating this computer… The page reloads when Alweice Hub is back.',
  batchRunning: 'Updating…',
  batchSummary: (done: number, upToDate: number, failed: string[], canceled: string[]) =>
    [
      done > 0 ? `Updated ${done}.` : '',
      upToDate > 0 ? `Already up to date: ${upToDate}.` : '',
      failed.length > 0 ? `Failed: ${failed.join(', ')}.` : '',
      canceled.length > 0 ? `Canceled: ${canceled.join(', ')}.` : '',
    ]
      .filter((part) => part !== '')
      .join(' '),
  retry: 'Retry',
  mismatch:
    "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",

  detectedClis: 'Detected CLIs',
  columnName: 'Name',
  columnType: 'Type',
  columnStatus: 'Status',
  defaultSuffix: ' (default)',
  refresh: 'Refresh',
  rename: 'Rename',
  remove: 'Remove',
  defaultAgent: 'Default',
  setDefault: 'Set as default',
  clearDefault: 'Clear default',
  save: 'Save',
  cancel: 'Cancel',
  add: 'Add',
  scanAgain: 'Scan again',
  fieldType: 'Type',
  fieldName: 'Name',
  suggestions: 'Suggestions',
  status: {
    ok: 'Ready',
    not_signed_in: 'Not signed in',
    cli_not_found: 'CLI not found',
    dir_missing: 'Folder missing',
  },
  signInStarting: 'Starting sign-in…',
  signInPaste: 'Open the sign-in page, then paste the code it gives you.',
  signInEnter: 'Open the sign-in page and enter this code.',
  signInIncomplete: 'That code is not complete. Copy all of it and paste it again.',
  signInChecking: 'Checking the code…',
  signInDone: 'Signed in.',
  signInFailed: (reason: string) => `Sign-in failed. ${reason}`,
  signInReason: {
    code_not_accepted: 'The code was not accepted.',
    no_link: 'The agent gave no sign-in link.',
    stopped: "The agent's sign-in stopped.",
    lost: 'The connection to this machine was lost.',
    restarted: 'The Hub was restarted.',
  },
  signInAgentRemoved: (name: string) => `${name}: Sign-in failed. This agent was removed.`,
  signInTimedOut: 'Sign-in timed out after 15 minutes.',
  openSignInPage: 'Open sign-in page',
  copyLink: 'Copy link',
  pasteCode: 'Paste code',
  removeAgentRunning: (count: number) => `${count} of them are running and will be ended.`,

  sessionId: 'Session ID',
  copy: 'Copy',
  copied: 'Copied',
  copyFailed: "Couldn't copy",
  toolFailed: 'Failed',
  send: 'Send',
  stop: 'Stop',
  stopping: 'Stopping…',
  contextPercent: (n: number) => `Ctx ${n}%`,
  contextTokens: (used: string, size: string) => `${used} / ${size} tokens`,
  context: 'Context',
  contextUsed: (used: string, size: string, percent: number) =>
    `${used} of ${size} tokens · ${percent}%`,
  contextUnknown: (agentName: string) => `${agentName} doesn't say what fills its context.`,
  couldntReadContext: "Couldn't read what fills the context.",
  autoCompact: 'Auto compact',
  autoCompactAbout:
    'When a turn is done and a conversation has used this much of its context, the Hub compacts it. Each conversation can have its own setting.',
  autoCompactOutdated: 'Update the Hub on this machine to use auto compact.',
  autoCompactAt: (threshold: number) => (threshold === 0 ? 'Off' : `${threshold}%`),
  autoCompactDefault: (threshold: string) => (threshold === '' ? 'Default' : `Default (${threshold})`),
  couldntStop: (why: string) => `Couldn't stop: ${why}`,
  queued: 'Queued',
  sendNow: 'Send now',
  sendingNow: 'Sending…',
  couldntSendNow: (why: string) => `Couldn't send now: ${why}`,
  readWithNext: (agentName: string) => `${agentName} will read this with your next message`,
  compactConversation: 'Compact conversation',
  compactionBusy: 'A compaction is already queued or running',
  slashCommand: (name: string, args: string) => (args ? `/${name} ${args}` : `/${name}`),
  slashCommands: 'Commands',
  earlierConversations: 'Earlier conversations',
  noMatchingEarlier: 'No matching conversations.',
  inSidebar: 'In sidebar',
  queuedCommand: (label: string, args: string) => `${label}: ${args}`,
  cancelQueued: (noun: string) => `Cancel ${noun}`,
  notSent: 'Not sent',
  cancelled: 'Cancelled',
  modelLabel: 'Model',
  effortLabel: 'Effort',
  end: 'End',
  couldntResume: (why: string) => `Couldn't resume: ${why}`,
  exited: (agentName: string, why: string) => `${agentName} exited: ${why}`,
  interrupted: 'Interrupted.',
  turnError: (message: string) => `This turn failed: ${message}`,
  resumedNotice: 'Resumed this conversation.',
  modeNotSetBack: (name: string, why: string) =>
    `Resumed, but couldn't set the mode back to ${name}: ${why} Set the mode you want, then send a message to go on.`,
  modelNotSetBack: (name: string, why: string) =>
    `Resumed, but couldn't set the model back to ${name}: ${why}`,
  effortNotSetBack: (name: string, why: string) =>
    `Resumed, but couldn't set the effort back to ${name}: ${why}`,
  notAskedToGoOn: (why: string) => `Resumed, but not asked to go on: ${why}`,
  removeLiveSessionConfirm: (title: string, agentName: string) =>
    `End and remove "${title}" from Alweice Hub? The agent will be stopped. The conversation stays in ${agentName}'s own history; you can bring it back later with /resume.`,
  removeSessionConfirm: (title: string, agentName: string) =>
    `Remove "${title}" from Alweice Hub? The conversation stays in ${agentName}'s own history; you can bring it back later with /resume.`,

  starting: 'Starting…',
  noAvailableAgents: 'No available agents.',

  newDialog: 'New',
  fieldAgentOrTerminal: 'Agent or terminal',
  fieldShell: 'Shell',
  fieldWorkingFolder: 'Working folder',
  workingFolderPlaceholder: 'Absolute path',
  recentFolders: 'Recent folders',
  close: 'Close',

  browseFolders: 'Browse folders',
  chooseFolder: 'Choose a folder',
  folderUp: 'Up one folder',
  folderCurrent: 'Current folder',
  folderGo: 'Go',
  folderDrives: 'Drives',
  folderEmpty: 'No folders here.',
  folderOpen: (name: string) => `Open ${name}`,
  folderPick: 'Use this folder',

  untitledConversation: 'New conversation',
  mailFrom: (title: string, agent: string, machine: string) => `From ${title} (${agent}, ${machine})`,
  taskFrom: (title: string, agent: string, machine: string) =>
    `Task from ${title} (${agent}, ${machine})`,
  leadFrom: (title: string, agent: string, machine: string) =>
    `From your lead, ${title} (${agent}, ${machine})`,
  reportAbout: (title: string, agent: string, machine: string) => `${title} (${agent}, ${machine})`,
  reportDone: 'Done',
  reportFailed: (reason: string) => (reason === '' ? 'Failed' : `Failed: ${reason}`),
  reportUsageLimit: 'Failed · usage limit',
  reportStopped: 'Stopped',
  reportEnded: 'Ended',
  reportAsks: (title: string) => `Asks: ${title}`,
  reportStillWaiting: (title: string) => `Still waiting: ${title}`,
  reportJoined: 'Joined your team',
  reportLeft: 'Left your team',
  reportRemoved: 'Removed from the Hub',
  reportAnswered: (label: string) => `Answered by you: ${label}`,
  reportBackground: (count: number) =>
    `${counted(count, 'background task', 'background tasks')} running`,
  toldWorker: (text: string) => `You told it: ${text}`,
  mailFromHub: (machine: string) =>
    machine === '' ? 'From Alweice Hub' : `From Alweice Hub (${machine})`,
  hubAsksToStop: 'Asked to stop at a safe point: Alweice Hub is about to restart.',
  hubUpdated: (version: string) => `Alweice Hub was updated to ${version}.`,
  hubRestarted: 'Alweice Hub restarted.',
  hubNotUpdated: 'Alweice Hub was not updated.',
  hubAskedToGoOn: 'Asked to go on.',
  hubAskedToCheckSchedules: 'Asked to check its schedules.',
  hubMessage: 'A message from Alweice Hub.',
  conversations: 'Conversations',
  needsYou: 'Needs you',
  statusMark: {
    working: 'Working',
    background: 'Background tasks running',
    idle: 'Idle',
    waiting: 'Needs you',
    waitingLead: 'Waiting for lead',
    ended: 'Ended',
    failed: 'Failed',
    done: 'Done',
  },
  statusGroup: {
    working: 'Working',
    background: 'Background',
    idle: 'Idle',
    waiting: 'Needs you',
    ended: 'Ended',
    failed: 'Failed',
    done: 'Done',
  },
  backgroundDetail: (items: readonly { kind: BackgroundKind }[]) =>
    backgroundWords
      .flatMap(([kind, one, many]) => {
        const n = items.filter((i) => i.kind === kind).length
        return n > 0 ? [counted(n, one, many)] : []
      })
      .join(' · '),
  showBackground: 'Show background tasks',
  hideBackground: 'Hide background tasks',
  backgroundKind,
  elapsed: (ms: number) => {
    const sec = Math.floor(Math.max(0, ms) / 1000)
    if (sec < 60) return `${sec}s`
    const min = Math.floor(sec / 60)
    if (min < 60) return `${min}m`
    return `${Math.floor(min / 60)}h ${min % 60}m`
  },
  newConversation: 'New conversation',
  newConversationIn: (folder: string) => `New conversation in ${folder}`,
  start: 'Start',
  lookingForEarlier: 'Looking for earlier conversations…',
  noEarlier: (agentName: string, folder: string) =>
    `No earlier conversations for ${agentName} in ${folder}.`,
  listConversationsFailed: (agentName: string, why: string) =>
    `Couldn't list ${agentName}'s conversations: ${why}`,
  couldntStartConversation: (why: string) => `Couldn't start the conversation: ${why}`,
  agentSettings: 'Agent settings',
  noAgentFound:
    'No supported agent was found on this machine (Claude Code, Antigravity CLI, Codex). Install one, then scan again.',
  noAgentsRegistered:
    'No agents registered on this machine. Add one above to pick it for new conversations.',
  addAnAgent: 'Add an agent',
  configFolder: 'Config folder',
  configFolderPlaceholder: 'Leave empty for the default folder',
  namePlaceholder: 'e.g. claude work',
  versionUnknown: 'Unknown version',
  removeAgentConfirm: (name: string, folder: string) =>
    `Remove "${name}"? Removes only this entry from the Hub; the folder ${folder} is left alone.`,
  removeAgentConversations: (count: number) =>
    `Its ${count} conversation(s) will also be removed from the list.`,
  sendAnswers: 'Send answers',
  ownAnswer: 'Your own answer',
  replyToRequest: 'Reply in your own words',
  replyHint: 'Sending a reply means no for now. The agent reads it, then goes on.',
  sendReply: 'Send reply',
  permissionMode: 'Permission mode',
  settingRejected: (why: string) => `The agent didn't accept this setting: ${why}`,
  resumeConversation: 'Resume conversation',
  returning: 'Resuming…',
  resumingConversation: (agentName: string) =>
    `Resuming… reading the conversation and starting ${agentName}`,
  connectionLost: 'Lost the connection to Alweice Hub. Reconnecting…',
  readingConversation: (agentName: string) => `Reading the conversation from ${agentName}…`,
  conversationEnded: 'This conversation has ended.',
  startedElsewhere: 'This conversation was started by another Hub.',
  terminal: 'Terminal',
  terminals: 'Terminals',
  endTerminal: (name: string) => `End ${name}`,
  terminalReconnecting: 'Reconnecting…',
  terminalOffline: (machine: string) =>
    `${machine} is offline. Your command may still be running there.`,
  terminalEnded: {
    exit: 'This shell has ended.',
    'hub-stopped': 'This terminal ended when Alweice Hub restarted.',
  },
  terminalsOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to use terminals there.`,
  cantReadShells: "Couldn't read the shells of this machine.",
  openTerminalHere: 'Open terminal here',
  startNewShell: 'Start a new shell',
  terminalElsewhere: 'This terminal is used from another Hub.',
  typeACommand: 'Type a command',
  terminalKeys: {
    Escape: 'Esc',
    Tab: 'Tab',
    ctrl: 'Ctrl',
    ctrlC: 'Ctrl+C',
    ArrowLeft: 'Left',
    ArrowUp: 'Up',
    ArrowDown: 'Down',
    ArrowRight: 'Right',
  },
  terminalOptions: 'Terminal options',
  terminalStillRunning: (name: string) => `${name} is still running`,
  endsPrograms: 'Ending it also ends these programs:',
  programTimes: (program: string, n: number) => `${program} × ${n}`,
  endIt: 'End it',
  directTyping: 'Direct typing',
  cantReadClipboard:
    "This browser doesn't let the page read the clipboard. Touch and hold the text field, then choose Paste.",
  pasteLines: (n: number) => (n === 1 ? 'Paste 1 line?' : `Paste ${n} lines?`),
  pasteLinesRun: 'This shell runs each line as soon as it is pasted.',
  takeOver: 'Take over',
  couldntTakeOver: (why: string) => `Couldn't take over: ${why}`,
  couldntTakeOverOne: (title: string, why: string) => `Couldn't take over "${title}": ${why}`,
  cantReachTeam: (members: readonly { title: string; machine: string }[]) =>
    [
      "Can't take over the team. This Hub can't reach:",
      ...members.map((m) => `${m.title || 'New conversation'} · ${m.machine}`),
      'Connect that machine, or move the conversation out of the team on its own Hub.',
    ].join('\n'),
  agentWorking: 'Working…',
  compacting: 'Compacting conversation…',
  compacted: (trigger: CompactionTrigger) =>
    `Conversation compacted · ${trigger === 'hub' ? 'auto by the Hub' : trigger}`,
  noContent: 'This conversation has no content.',
  conversationUnavailable: "This conversation's history is no longer available.",
  messagePlaceholder: 'Type a message',
  messagePlaceholderBusy: 'The agent is still working; it reads your message after this step',
  messageHint: 'Enter to send, Shift + Enter for a new line',
  searchConversations: 'Search title, folder, agent',
  clearSearch: 'Clear search',
  noMatching: 'No matching conversations',
  hideSidebar: 'Hide sidebar',
  showSidebar: 'Show sidebar',
  resizeSidebar: 'Drag to resize, double-click to reset',
  resizeParts: 'Drag to resize',
  files: 'Files',
  sidePanel: 'Side panel',
  nameWithDetails: (name: string, details: string[]) => [name, ...details].join(', '),
  allTabs: 'All tabs',
  moveToNewWindow: 'Move to new window',
  moveToMainWindow: 'Move to main window',
  windowBlocked:
    'Your browser blocked the new window. Allow pop-ups for this site, then try again.',
  windowsBlocked: (n: number) =>
    `Your browser blocked ${n} ${n === 1 ? 'window' : 'windows'}. Allow pop-ups for this site, then reload.`,
  tabCount: (n: number) => `${n} tabs`,
  linkGone: 'This link no longer works.',
  diffStatus: { modified: 'Modified', added: 'Added', deleted: 'Deleted', renamed: 'Renamed' },
  renamedFrom: (path: string) => `from ${path}`,
  diffNotShown: {
    binary: "This file can't be shown.",
    tooLarge: 'This file is too large to show.',
    noLines: 'No lines changed.',
  },
  noDiff: {
    uncommitted: 'No uncommitted changes in this file.',
    committed: 'No committed changes in this file.',
  },
  pulls: 'Pull requests',
  mergePull: 'Merge',
  approvePull: 'Approve',
  mergeMethod: 'Merge method',
  mergeMethods: { squash: 'Squash', merge: 'Merge commit', rebase: 'Rebase' },
  deleteBranch: 'Delete branch',
  branchNotDeleted: (why: string) => `Merged, but the branch was not deleted: ${why}`,
  newCommits: 'This PR has new commits. Check it again.',
  pullNumberAndTime: (number: number, when: string) => ` #${number} · ${when}`,
  pullReason: {
    draft: 'Draft',
    noPermission: 'No permission to merge',
    conflicts: 'Conflicts',
    changesRequested: 'Changes requested',
    buildFailed: 'Build failed',
    buildRunning: 'Build running',
    needsApproval: 'Needs approval',
    openTasks: 'Open tasks',
  },
  pullBehind: (target: string | null) => `Behind ${target ?? 'the target branch'}`,
  cantMergeYet: "Can't merge yet",
  pullChecking: 'Checking…',
  pullBuild: { running: 'Build running', failed: 'Build failed', passed: 'Build passed' },
  pullBy: (author: string) => `By ${author}`,
  pullFiles: (n: number) => counted(n, 'file', 'files'),
  openWebsite: 'Open website',
  pullsToDealWith: (n: number) =>
    counted(n, 'pull request you can deal with', 'pull requests you can deal with'),
  reviewerStatus: {
    approved: 'Approved',
    changes: 'Changes requested',
    waiting: 'No answer yet',
  },
  moreReviewers: (n: number) => counted(n, 'more reviewer', 'more reviewers'),
  cantReadHost: (host: string, why: string) => `Can't read ${host}: ${why}`,
  noPulls: 'No open pull requests',
  git: 'Git',
  gitChanges: 'Git changes',
  branch: 'Branch',
  toPush: 'To push',
  toPull: 'To pull',
  noChanges: 'No changes',
  remoteNotChecked: (why: string) => `Couldn't check the remote: ${why}`,
  moreFiles: (n: number) => `+${n} more`,
  moreFilesNotListed: 'More files are not listed.',
  noConversationForGit: 'Open a conversation to see its git changes.',
  folderNotInGit: 'This folder is not in git.',
  folderNotFollowed: 'No conversation uses this folder now.',
  gitOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to see its git changes.`,
  diffGroup: { uncommitted: 'Not committed', committed: 'Committed' },
  fileEmpty: 'This file is empty.',
  noPreview: 'No preview for this file.',
  fileGone: 'This file is no longer here.',
  fileUnreadable: 'Cannot read this file.',
  reopenWithEncoding: 'Reopen with encoding',
  wrapLines: 'Wrap lines',
  download: 'Download',
  editSaving: 'Saving…',
  editSaved: 'Saved',
  editNotSaved: 'Not saved',
  editTooBig: 'This file is too big to edit here.',
  editDenied: "You can't edit this file. The Hub has no permission to change it.",
  editUnreadable: (encoding: string) =>
    `Some text can't be read as ${encoding}. Choose the right encoding to edit this file.`,
  editOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to edit its files.`,
  modeView: 'View',
  modeEdit: 'Edit',
  editSettleFirst: 'Save or discard your changes first.',
  editChanged: 'This file was changed while you were editing.',
  editDeleted: 'This file was deleted or moved while you were editing.',
  editOffline: (name: string) =>
    `${name} is offline. Your text is kept in this browser and will be saved when it is back.`,
  editNoHub:
    "Can't reach Alweice Hub. Your text is kept in this browser and will be saved when it is back.",
  editIncompatible:
    "This machine's Alweice Hub version doesn't match this one. Your text is kept in this browser.",
  editUnencodable: (encoding: string, char: string) => `${encoding} can't store "${char}".`,
  editFailed: (reason: string) => `Could not save: ${reason}`,
  editCannotKeep: "Not saved. This browser can't keep your text, so don't close this page.",
  editCompare: 'Compare',
  editBack: 'Back to editing',
  editKeepMine: 'Keep mine',
  editUseTheirs: 'Use theirs',
  editSaveAgain: 'Save it again',
  editDiscard: 'Discard',
  editCloseAnyway: (name: string) =>
    `${name} has changes that can't be saved. Close it anyway?`,
  editConvert: 'Convert to UTF-8',
  editMine: 'Mine',
  editOnDisk: 'On disk',
  editMoreLines: (n: number | string) => `${n} more lines`,
  places: 'Places',
  yourFolders: 'Your folders',
  agentFolders: 'Agent folders',
  home: 'Home',
  upOneLevel: 'Up one level',
  setAsRoot: 'Set as root',
  downloadZip: 'Download as zip',
  folderIsEmpty: 'This folder is empty.',
  filesOffline: (name: string) => `${name} is offline.`,
  filesOfflineStale: (name: string) => `${name} is offline. This may be out of date.`,
  filesOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to browse its files.`,
  filesManageOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to manage its files.`,
  downloadTooMany: (n: number) => `Select at most ${n} items to download.`,
  moreActions: 'More actions',
  newFolderHere: 'New folder here',
  newFolder: 'New folder',
  select: 'Select',
  deleteItem: 'Delete',
  nSelected: (n: number) => `${n} selected`,
  clearSelection: 'Clear selection',
  lockHub: 'Hub needs this folder.',
  lockTrash: 'Use Recently deleted to manage the trash.',
  lockRoot: "Drives and your home folder can't be changed.",
  noTrashAsk: "Can't move this to the trash here. Delete it permanently?",
  pasteTooMany: (n: number) => `Select at most ${n} items to paste.`,
  cut: 'Cut',
  paste: 'Paste',
  copyPath: 'Copy path',
  pathsCopied: (n: number) => (n === 1 ? 'Path copied.' : `${n} paths copied.`),
  pathsCopyFailed: (n: number) =>
    n === 1 ? "Couldn't copy the path." : "Couldn't copy the paths.",
  dropMove: 'Move',
  copyingProgress: (i: number, n: number, done: string, total: string) =>
    `Copying ${i} of ${n} · ${done} / ${total}`,
  movingProgress: (i: number, n: number, done: string, total: string) =>
    `Moving ${i} of ${n} · ${done} / ${total}`,
  oneItem: '1 item',
  workFoldersAsk: (n: number) =>
    `${counted(n, 'chat works', 'chats work')} in this folder:`,
  workingNow: ' (working now)',
  continue: 'Continue',
  transferOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to copy files between machines.`,
  noTrashTitle: (machine: string) => `${machine} can't keep these in the trash.`,
  afterCopying: 'After copying:',
  deleteOriginalsForever: 'Delete originals permanently',
  keepOriginals: 'Keep originals',
  cantReachShort: "Can't reach this machine.",
  transfersButton: (n: number) => (n === 0 ? 'Transfers' : `Transfers ${n}`),
  transfersBadge: (n: number) => (n > 99 ? '99+' : `${n}`),
  transfersTitle: 'Transfers',
  transferName: (name: string, count: number) =>
    count > 1 ? `${name} and ${count - 1} more` : name,
  transferDirection: (from: string, to: string) => `${from} → ${to}`,
  transferProgress: (done: string, total: string, pct: number, speed: string, eta: string) =>
    `${done} / ${total} · ${pct}% · ${speed}/s · ${eta} left`,
  notKnown: '—',
  transferQueued: 'Queued',
  transferWaitOffline: (machine: string) => `Waiting — ${machine} is offline`,
  transferWaitNeeds: (machine: string, version: string) =>
    `Waiting — ${machine} needs Hub ${version}`,
  transferWaitUpdating: (machine: string) => `Waiting — ${machine} is updating`,
  transferDone: 'Done',
  transferPartly: (n: number) => `Partly done · ${n} failed`,
  transferFailed: 'Failed',
  clearFinished: 'Clear finished',
  noTransfers: 'No transfers.',
  transfersUnreadable: "Can't load transfers.",
  reasonChanged: 'changed while copying',
  uploadStopped: 'The upload stopped.',
  upload: 'Upload',
  uploadHere: 'Upload here',
  uploadFiles: 'Upload files',
  uploadFolder: 'Upload folder',
  uploadingProgress: (i: number, n: number, name: string, done: string, total: string) =>
    `Uploading ${i} of ${n} · ${name} · ${done} / ${total}`,
  conflictExists: (name: string) => `${name} already exists here.`,
  replace: 'Replace',
  keepBoth: 'Keep both',
  skip: 'Skip',
  applyToRemaining: 'Apply to the remaining conflicts',
  undo: 'Undo',
  details: 'Details',
  deletedOne: (name: string) => `Deleted ${name}.`,
  deletedMany: (n: number) => `Deleted ${n} items.`,
  doneOne: (action: string, name: string) => `${action} ${name}.`,
  doneMany: (action: string, n: number) => `${action} ${n} items.`,
  donePartly: (action: string, m: number, n: number, k: number) =>
    `${action} ${m} of ${n}.${k > 0 ? ` ${k} failed.` : ''}`,
  reasonInUse: 'in use by another program',
  reasonDenied: 'permission denied',
  reasonDiskFull: 'disk is full',
  reasonUnknown: 'something went wrong',
  reasonGone: 'no longer here',
  stillInTrash: 'still in Recently deleted',
  reasonSkippedNew: 'skipped: a new item with this name appeared',
  savedAs: (name: string) => `saved as ${name}`,
  recentlyDeleted: 'Recently deleted',
  backToFiles: 'Back to files',
  deletedAt: (time: string) => `Deleted ${time}`,
  replacedAt: (time: string) => `Replaced ${time}`,
  restore: 'Restore',
  deleteForever: 'Delete permanently',
  emptyTrash: 'Empty trash',
  sizeUnknown: '…',
  trashEmpty: 'The trash is empty.',
  trashUnreadable: "Can't load the trash.",
  actionOn: (action: string, name: string) => `${action}: ${name}`,
  deleteForeverAsk: (name: string) => `Delete ${name} permanently? This can't be undone.`,
  deleteManyForeverAsk: (n: number) => `Delete ${n} items permanently? This can't be undone.`,
  emptyTrashAsk: (n: number) =>
    `Empty the trash? ${counted(n, 'item', 'items')} will be permanently deleted.`,
  fileSize: (n: number) =>
    n < 1024
      ? `${n} B`
      : n < 1024 ** 2
        ? `${(n / 1024).toFixed(1)} KB`
        : n < 1024 ** 3
          ? `${(n / 1024 ** 2).toFixed(1)} MB`
          : `${(n / 1024 ** 3).toFixed(1)} GB`,
  encodingName: {
    'utf-8': 'UTF-8',
    'utf-16le': 'UTF-16 LE',
    'utf-16be': 'UTF-16 BE',
    big5: 'Big5',
    gbk: 'GBK',
    gb18030: 'GB18030',
    shift_jis: 'Shift JIS',
    'euc-jp': 'EUC-JP',
    'euc-kr': 'EUC-KR',
    'windows-1252': 'Windows-1252',
  } as Record<string, string | undefined>,
  zoomIn: 'Zoom in',
  zoomOut: 'Zoom out',
  zoomFit: 'Fit',
  zoomLevel: (percent: number) => `${percent}%`,
  panelMachine: 'Machine',
  pinPanel: 'Pin this panel',
  unpinPanel: 'Unpin and follow the chat',
  newPanel: 'New panel',
  mainPanel: 'Main',
  closePanel: 'Close panel',
  openConversationList: 'Open conversation list',
  deleteConversation: (title: string) => `Delete “${title}”`,
  conversationDetails: 'Conversation details',
  justNow: 'just now',
  minutesAgo: (n: number) => `${n}m ago`,
  hoursAgo: (n: number) => `${n}h ago`,
  yesterday: 'yesterday',
  emptyNoAgentsTitle: 'No agents registered yet',
  emptyNoAgentsHint: 'Add the agents on this machine in Agent settings, then start a conversation.',
  sidebarNoAgents: 'No agents registered yet.',
  emptyNoConversationsTitle: 'No conversations yet',
  emptyNoConversationsHint:
    'Pick a registered agent and a working folder to start your first conversation.',
  sidebarNoConversations: 'No conversations on this machine yet',
  emptyPickTitle: 'Pick a conversation',
  emptyPickHint: 'Choose one on the left, or start a new one.',
  jumpToLatest: 'Jump to latest',
  copyCode: 'Copy code',
  outputTruncated: 'Output truncated',
  toolVerb: {
    read: 'Read',
    edit: 'Edit',
    write: 'Write',
    delete: 'Delete',
    move: 'Move',
    search: 'Search',
    execute: 'Run',
    think: 'Think',
    fetch: 'Fetch',
    switch_mode: 'Switch mode',
    web_search: 'Web search',
    skill: 'Use skill',
    agent: 'Delegate',
    todos: 'Check to-dos',
    picture: 'Show picture',
    team: 'Use team tool',
    other: 'Use tool',
  },
  teamVerb: {
    list_agents: 'List agents',
    create_worker: 'Open worker',
    stop_worker: 'Stop worker',
    end_worker: 'End worker',
    answer_worker: 'Answer worker',
    ask_user: 'Ask you for',
  } as Partial<Record<string, string>>,
  workerAsks: 'asks',
  leadsNote: "Lead's note",
  noLongerNeeded: 'No longer needed',
  cantAnswerNow: {
    updating: (machine: string) => `${machine} is updating.`,
    offline: (machine: string) =>
      `${machine} is offline. You can answer once it's connected again.`,
    incompatible: (machine: string) =>
      `The Alweice Hub version on ${machine} doesn't match this one.`,
  },
  workerElsewhere: 'This worker was started by another Hub. Answer it there.',
  leadDecided: (label: string, title: string) => `${label}: ${title}`,
  toolRunning: 'Running',
  copyEditedCode: 'Copy the edited code',
  copyToolOutput: 'Copy tool output',

  pictureExpired: 'Picture expired',
  pictureUnavailable: 'Picture unavailable',
  pictureEnlarge: 'Enlarge',
  pictureOpenInNewTab: 'Open in new tab',
  pictureOpenAgain: 'Tap Open in new tab again.',
  pictureNumber: (n: number) => `Picture ${n}`,
  addPictures: 'Add pictures',
  removePicture: 'Remove picture',
  dropPictures: 'Drop pictures here',
  pictureNotOpenable: (name: string) => `${name} is not a picture this browser can open.`,
  tooManyPictures: 'A message can have 5 pictures.',
  couldntAddPicture: (name: string, why: string) => `Couldn't add ${name}: ${why}`,
  removePicturesFirst: 'Remove the pictures and files to run a command.',
  dropFiles: 'Drop files here',
  removeFile: 'Remove file',
  foldersNotAdded: "Folders can't be added to a message.",
  otherMachineNotAdded: "The agent can't read files on another machine.",
  sentPictureGone: 'This picture is no longer kept.',
  sentPictureFailed: "Couldn't load this picture.",
  diffStat: (added: number, removed: number) => `${added} lines added, ${removed} removed`,
  changedFiles: (count: number) => (count === 1 ? '1 file' : `${count} files`),
  openFile: 'Open file',
  todoCreated: (count: number) => `Created ${count} ${count === 1 ? 'task' : 'tasks'}`,
  todoAdded: (name: string) => `Added: ${name}`,
  todoStarted: (name: string) => `Started: ${name}`,
  todoCompleted: (name: string) => `Completed: ${name}`,
  todoRemoved: (name: string) => `Removed: ${name}`,
  todoManyCompleted: (count: number) => `${count} completed`,
  todoManyStarted: (count: number) => `${count} started`,
  todoManyAdded: (count: number) => `${count} added`,
  todoManyRemoved: (count: number) => `${count} removed`,
  todoMany: (parts: string[]) => `Tasks: ${parts.join(' \u00b7 ')}`,
  todoUnchanged: 'Tasks unchanged',
  todoChecked: 'Checked tasks',
  tasks: (done: number, total: number) => `Tasks ${done}/${total}`,
  showTasks: 'Show tasks',
  hideTasks: 'Hide tasks',
  groupSummary: (summary: Summary) =>
    summaryWords
      .flatMap(([kind, one, many]) => {
        const n = summary.counts[kind] ?? 0
        return n > 0 ? [counted(n, one, many)] : []
      })
      .join(' · '),
  failedCount: (n: number) => `· ${n} failed`,
  thinking: 'Thinking',
  thinkingNow: 'Thinking…',
  showThinking: 'Show thinking',
  hideThinking: 'Hide thinking',
  find: 'Find',
  noResults: 'No results',
  previousMatch: 'Previous match',
  nextMatch: 'Next match',
  closeSearch: 'Close search',
  matchCount: (i: number, n: number) => `${i}/${n}`,
  pinned: 'Pinned',
  pin: 'Pin',
  unpin: 'Unpin',
  folderNotFound: 'Folder not found',
  cantReadGit: "Can't read git",
  cantReadGitWhy: (why: string) => `Can't read git: ${why}`,
  detachedAt: (sha: string) => `detached @ ${sha}`,
  notOnAnyBranch: 'Not on any branch',
  groupBy: 'Group by',
  groupByName: { project: 'Project', status: 'Status' },
  sortBy: 'Sort by',
  sortByName: { added: 'Added', lastSent: 'Last sent' },
  viewOptions: 'View options',
  moveToTeam: 'Move to team…',
  moveToTeamTitle: 'Move to team',
  removeFromTeam: 'Remove from team',
  endTeam: 'End team',
  move: 'Move',
  teamsToJoin: 'Teams to move it to',
  noOtherLead: 'No other conversation to move it to.',
  moveTeamConfirm: (title: string, workers: number, to: string) =>
    `Move ${workers + 1} conversations to the team of "${to}"? "${title}" and its ${
      workers === 1 ? 'worker both' : `${workers} workers all`
    } become workers there.`,
  couldntMove: (title: string, why: string) => `Couldn't move "${title}": ${why}`,
  couldntEnd: (title: string, why: string) => `Couldn't end "${title}": ${why}`,
  couldntRemove: (title: string, why: string) => `Couldn't remove "${title}": ${why}`,
  leadHasWorkers: (title: string, workers: number, working: number) =>
    `"${title}" has ${counted(workers, 'worker', 'workers')}${
      working > 0 ? `, ${working} still working` : ''
    }.`,
  removeOnlyLead: 'Remove only this conversation',
  workersStay: 'Its workers stay, each on its own.',
  removeWholeTeam: 'Remove the whole team',
  agentLeadsOthers: 'Some of its conversations lead workers of other agents.',
  keepWorkers: 'Keep those workers',
  removeWorkersToo: 'Remove those workers too',
  stillMoving: (title: string) =>
    `"${title}" is still being moved. Wait until that is done, then move it again.`,
  tryAgainForRest: 'Try again to finish the rest.',
  teamSummary: (count: number, working: number) =>
    working > 0 ? `${count} sessions · ${working} working` : `${count} sessions`,
  usagePanel: 'Usage',
  usageCurrent: 'Current',
  extraUsagePaused: (time: string) =>
    `Stopped before using extra usage, which costs money. The plan resets ${time}.`,
  extraUsageSpending: (time: string) =>
    `Stopped: it began to use extra usage, which costs money. The plan resets ${time}.`,
  useExtraUsage: 'Use extra usage',
  usageNotSignedIn: 'Not signed in',
  usageUnavailable: 'Unavailable',
  usageStale: 'updates when this account runs again',
  usagePercent: (n: number) => `${n}%`,
  usageNoReset: '—',
  usageSoon: '<1m',
  usageMinutes: (m: number) => `${m}m`,
  usageHours: (h: number, m: number) => `${h}h ${m}m`,
  usageDays: (d: number, h: number) => `${d}d ${h}h`,
  usageUpdated: (time: string) => `Updated ${time}`,
  usageTip: (parts: string[]) => parts.join(' · '),
  usageOffline: 'Offline',
  usageIncompatible: 'Incompatible',
  usageMachineLabel: (name: string, state: string | null) =>
    state === null ? name : `${name} · ${state}`,
  pushKind: { needs_you: 'Needs you', done: 'Done', failed: 'Failed' },
  pushFailedFor: { quota: 'Failed · usage limit' },
  pushScheduleWaits: (machine: string) => `Waiting for ${machine}`,
  pushKindOn: (kind: string, machine: string) => `${kind} · ${machine}`,
  pushTestBody: 'Notifications are on for this device.',
  pushOtherBody: 'Something changed in Alweice Hub.',
  pushTransfer: {
    done: 'Transfer done',
    partial: 'Transfer partly done',
    failed: 'Transfer failed',
    stuck: 'Transfer stuck',
  },
  pushTransferBody: (name: string, to: string) => `${name} → ${to}`,
  pushTransferFailed: (n: number) => ` · ${n} failed`,
  pushTransferOffline: (machine: string) => ` · ${machine} is offline`,
  pushTransferNeeds: (machine: string, version: string) => ` · ${machine} needs Hub ${version}`,
  pushTransferUpdating: (machine: string) => ` · ${machine} is updating`,
  pushHubUpdated: (version: string) => `Alweice Hub was updated to ${version}`,
  pushHubNotUpdated: "Couldn't update Alweice Hub",
  pushPlugins: {
    updated: 'Plugins updated',
    plugin: (name: string, version: string | null, off: string[]) =>
      (version === null ? name : `${name} ${version}`) +
      (off.length === 0 ? '' : ` (turned off in ${off.join(', ')})`),
    couldntUpdate: (plugin: string) => `Couldn't update ${plugin}`,
    couldntUpdateMany: (n: number) => `Couldn't update ${n} plugins`,
    couldntUpdateSome: "Couldn't update some plugins",
    couldntCheck: (marketplace: string) => `Couldn't check ${marketplace} for updates`,
    couldntCheckMany: "Couldn't check for updates",
    list: (names: string[], more: number) =>
      names.join(', ') + (more === 0 ? '' : `, and ${more} more`),
  },
  notificationsTurnOnFailed: (reason: string) =>
    `Couldn't turn on notifications: ${reason}. Try again.`,
  notificationsFailReason: {
    browser: "the browser couldn't subscribe",
    hub: "can't reach the Hub",
    pushService: "can't reach the push service",
    serviceUnknown: "this browser's push service isn't supported",
    gone: "the browser's subscription is no longer valid",
  },
  notificationsTurnOffFailed: "Couldn't turn off notifications. Try again.",
  notificationsOn: 'Notifications on',
  notificationsOff: 'Notifications off',
  turnOnNotifications: 'Turn on notifications',
  turnOffNotifications: 'Turn off',
  turningOnNotifications: 'Turning on…',
  notificationsUnsupported: "This browser can't show notifications.",
  notificationsNeedHttps: 'Notifications need an HTTPS address.',
  notificationsIosHomeScreen:
    'On iPhone, tap Share → Add to Home Screen, then open Alweice Hub from your Home Screen to turn on notifications.',
  notificationsBlocked:
    "Notifications are blocked for this site. Allow them in your browser's site settings, then try again.",
  notificationsStopped: 'Notifications stopped on this device.',

  httpStatus: (status: number) => `HTTP ${status}`,
  systemPrompt: 'System prompt',
  systemPromptOf: (agent: string) => `System prompt of ${agent}`,
  promptsUnreadable: (why: string) => `Couldn't read the system prompts: ${why}`,
  noAgentsHere: 'No agents on this machine yet.',
  openAgents: 'Open Agents',
  promptView: 'View',
  readPrompt: 'Read',
  editPrompt: 'Edit',
  makeBigger: 'Make bigger',
  makeSmaller: 'Make smaller',
  noPrompt: (agent: string) => `${agent} has no system prompt yet.`,
  writePrompt: (agent: string) => `${agent} has no system prompt yet. Write one here.`,
  promptNotSaved: 'Not saved yet',
  promptSaving: 'Saving…',
  promptSaved: 'Saved.',
  promptUsedNext: 'New conversations use it. In an open one, type /reload.',
  promptNotSavedWhy: (why: string) => `Couldn't save: ${why}`,
  promptUnreadable: (why: string) => `Couldn't read this file: ${why}`,
  promptFolderMissing: (path: string) => `This agent's folder is missing: ${path}`,
  promptTooLong: (agent: string, bytes: number) =>
    `${agent} reads only the first ${bytes.toLocaleString('en-US')} bytes. The rest is ignored.`,
  promptOverridden: (agent: string, file: string) =>
    `${agent} reads ${file} instead of this file.`,
  promptLinkTo: (path: string) => `Link to ${path}`,
  promptShared: (agents: string[]) =>
    `Also used by ${agents.join(', ')}: they change together.`,
  loadTheirPrompt: 'Load the new text',
  saveMyPrompt: 'Save mine',
  copyTo: 'Copy to…',
  copyPromptTo: (agent: string) => `Copy ${agent}'s prompt to`,
  promptCopyAll: 'All',
  promptRelation: { same: 'Same', different: 'Different', empty: 'Empty' },
  promptUnsaved: 'Not saved',
  promptReplaces: (agents: string[]) => `Replaces the whole prompt of ${agents.join(', ')}.`,
  promptReplacesUnsaved: (agents: string[]) =>
    `Unsaved text of ${agents.join(', ')} will be replaced too.`,
  copyPrompt: (savesFirst: boolean, count: number) =>
    (savesFirst ? 'Save and copy' : 'Copy') +
    (count === 0 ? '' : ` to ${count} agent${count === 1 ? '' : 's'}`),
  promptCopying: 'Copying…',
  promptCopied: (agents: string[]) => `Copied to ${agents.join(', ')}.`,
  promptNotCopied: (agent: string, why: string) => `Not copied to ${agent}: ${why}`,
  copyUndone: 'Copy undone',
  copyNotUndone: (agent: string, why: string) => `${agent} was not changed back: ${why}`,
  promptJustChanged: 'its file just changed. Check it and copy again.',
  promptChangedAfterCopy: 'its file changed after the copy.',
  promptChangedOutside: 'This file was changed somewhere else while you were editing.',

  variables: 'Variables',
  aboutVariables:
    'Agents use the shared value, unless you give one its own. New and resumed conversations use what you change here; one that is already open may not.',
  variablesOnlyInHub: (agent: string) =>
    `${agent} gets these only in conversations opened from the Hub, not in a terminal.`,
  variablesNotUpdated: (agent: string, why: string) => `Couldn't update ${agent}: ${why}`,
  noVariables: 'No variables yet.',
  variablesUnreadable: (why: string) => `Couldn't read the variables: ${why}`,
  sharedVariable: 'Shared',
  ownVariable: 'Own',
  hiddenVariable: '••••••',
  noSharedVariable: 'No shared value',
  variableOwnedBy: (agents: string[]) => `Own: ${agents.join(', ')}`,
  variableNotSet: 'Not set',
  showVariable: 'Show',
  hideVariable: 'Hide',
  variableNotShown: (why: string) => `Couldn't show it: ${why}`,
  variableAction: (action: string, name: string, agent?: string) =>
    `${action} ${name}${agent === undefined ? '' : ` for ${agent}`}`,
  editVariable: 'Edit',
  setOwnVariable: 'Set own value',
  useSharedVariable: 'Use shared',
  deleteVariable: 'Delete',
  deleteVariableConfirm: (name: string, agents: string[]) =>
    `Delete ${name}?` +
    (agents.length === 0
      ? ''
      : ` It is also deleted from the settings of ${agents.join(', ')}.`),
  deleteOwnVariableConfirm: (name: string, agent: string, inSettings: boolean) =>
    `Delete ${name} for ${agent}?` + (inSettings ? ' It is also deleted from its settings.' : ''),
  addVariable: 'Add variable',
  variableName: 'Name',
  variableValue: 'Value',
  variableFor: 'For',
  allAgents: 'All agents',
  newSharedVariable: (name: string) => `New shared value of ${name}`,
  newOwnVariable: (name: string, agent: string) => `New value of ${name} for ${agent}`,
  replacesShared: (names: string[]) => `Replaces the shared value of ${names.join(', ')}.`,
  replacesOwn: (name: string, agent: string) =>
    `Replaces the value of ${name} for ${agent}.`,
  pasteVariables: 'Paste many',
  variableLines: 'One NAME=value on each line',
  variableLinesShared: 'They are saved as shared values.',
  badVariableLine: (line: number, reason: string) => `Line ${line}: ${reason}`,
  noEqualsSign: 'there is no "="',
  noVariableName: 'there is no name',
  badVariableCharacter: "it has a character that can't be used",
  variableTooLong: 'it is longer than 32,000 characters',
  variableNotSaved: (why: string) => `Couldn't save: ${why}`,
  variablesTooBig: 'This is too much to save at once.',
  variableNotDeleted: (why: string) => `Couldn't delete it: ${why}`,
  variableNotDeletedFrom: (agent: string, why: string) =>
    `Couldn't delete it from ${agent}: ${why}`,
  everyMinute: 'Every minute',
  everyMinutes: (minutes: number) => `Every ${minutes} minutes`,
  everyHour: 'Every hour',
  everyHourAt: (minute: string) => `Every hour at :${minute}`,
  everyDayAt: (time: string) => `Every day ${time}`,
  weekdaysAt: (time: string) => `Weekdays ${time}`,
  everyWeekdayAt: (days: number[], time: string) => {
    const [only, ...others] = days
    const names =
      others.length === 0
        ? WEEKDAY_NAMES[only!]
        : days.map((day) => WEEKDAY_NAMES[day]!.slice(0, 3)).join(', ')
    return `Every ${names} ${time}`
  },
  everyMonthAt: (day: number, time: string) => `Day ${day} of every month ${time}`,
  onceAt: (day: string, time: string) => `Once, ${day} ${time}`,
  schedules: (count: number) => `Schedules (${count})`,
  mailFromSchedule: (name: string) => `From schedule ${name}`,
  openedBySchedule: (name: string) => `Opened by schedule ${name}`,
  scheduleClock: (name: string, next: string) => (next === '' ? name : `${name} · ${next}`),
  schedulePaused: 'Paused',
  scheduleNow: {
    script: 'Running its script',
    quota: 'Waiting for the usage limit to reset',
    update: 'Waiting for the update',
    offline: 'Waiting for the machine',
  },
  scheduleCheck: { nothing: 'Nothing to do', work: 'Found work', failed: 'Failed' },
  scheduleRun: {
    started: 'Started',
    done: 'Done',
    nothing: 'Nothing to do',
    failed: 'Failed',
    not_run: 'Not run',
  },
  scheduleNotYet: 'Not yet',
  scheduleWhen: 'When',
  scheduleFor: 'For',
  scheduleScript: 'Script',
  scheduleTask: 'Task',
  scheduleLastCheck: 'Last check',
  scheduleLastRun: 'Last run',
  scheduleNext: (moment: string) => `Next: ${moment}`,
  scheduleStopsAfter: (minutes: number) =>
    `Stops after ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`,
  scheduleLate: 'late',
  scheduleConversationGone: 'A conversation that was removed',
  otherSchedules: 'Other schedules of this conversation',
  runScheduleNow: 'Run now',
  pauseSchedule: 'Pause',
  resumeSchedule: 'Resume',
  deleteSchedule: 'Delete',
  deleteScheduleConfirm: 'Delete this schedule?',
  deleteScheduleNote: "It won't run again. Conversations it opened stay.",
} as const
