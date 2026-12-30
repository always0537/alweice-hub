// Every text the web app shows. Error messages and hints from the core are shown as the core
// sent them.
import type { BackgroundKind, MachineState, MachineView, MachineWarning } from './api'
import type { Summary, SummaryKind } from './components/conversation/turns'

/** `1 edit`, `2 edits`. */
const counted = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`

// What a card's background count calls each kind of background work, in the order it lists them.
const backgroundWords: [BackgroundKind, string, string][] = [
  ['subagent', 'subagent', 'subagents'],
  ['shell', 'shell', 'shells'],
  ['monitor', 'monitor', 'monitors'],
  ['scheduled', 'scheduled', 'scheduled'],
]

// What the background card calls each kind of background work, one piece at a time.
const backgroundKind: Record<BackgroundKind, string> = {
  subagent: 'subagent',
  shell: 'shell',
  monitor: 'monitor',
  scheduled: 'scheduled',
}

// What a summary row calls each kind of tool call, in the order it lists them.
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

/** `agents`, `agents and hooks`, `agents, hooks and commands`. */
const inWords = (words: string[]) =>
  words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words.at(-1)}`

const withCount = (what: string, n: number | null) => (n === null ? what : `${what} (${n})`)

export const texts = {
  appName: 'Alweice Hub',
  loading: 'Loading…',
  noPassword: 'Set a password first: run alweice-hub password set in a terminal.',
  passwordLabel: 'Password',
  signIn: 'Sign in',
  signOut: 'Sign out',
  signedOut: 'Signed out. Please sign in again.',
  tooManyWrongPasswords: "Too many wrong passwords. You've been signed out.",

  // The lock (PRD-27).
  lockNow: 'Lock now',
  lockedTitle: 'Alweice Hub is locked',
  usePasswordInstead: 'Use password instead',
  unlock: 'Unlock',
  lockUnreachable: "Can't reach the Hub. Retrying…",
  // Fingerprint unlock (passkeys, PRD-27).
  passkeyPromptTitle: 'Unlock with fingerprint or face next time?',
  passkeySetUp: 'Set up',
  passkeyNotNow: 'Not now',
  passkeyPasswordTitle: 'Enter your password to set up fingerprint unlock',
  passkeySetupFailed: "Couldn't set up fingerprint unlock. Try again.",
  passkeyCheckFailed: "Couldn't verify it's you. Try again or use your password.",
  // Settings (PRD-62), and its parts' names with `thisDevice`, `plugins`, `machines` and `devices`.
  settings: 'Settings',
  agents: 'Agents',
  theme: 'Theme',
  themeName: { monokai: 'Dark', light: 'Light' },
  notifications: 'Notifications',
  fingerprintUnlock: 'Fingerprint unlock',
  // The outside services (PRD-72).
  services: 'Services',
  aboutServices: 'About services',
  servicesWhen:
    'New tools reach a conversation when you start it, resume it or type /reload in it. Turning a tool off works at once.',
  servicesScope:
    'This only covers the tools the Hub gives your agents. Programs on your computer, such as jira-cli, are not affected.',
  servicesPerProject:
    'Turn a service on or off for each agent here, for all projects or for one. The settings of its tools are the same everywhere.',
  /** `machine`: its name, as for the plugins. */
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
  disconnectService: 'Disconnect',
  signInAgain: 'Sign in again',
  signingInToService: 'Signing in…',
  serviceAddressRefused: (service: string, origin: string) =>
    `If ${service} says this address is not allowed, open the Hub with localhost on the computer it runs on and connect there. Or ask your ${service} admin to allow ${origin}.`,
  serviceTools: (n: number) => withCount('Tools', n),
  toolGroup: { read: 'Read', write: 'Write' },
  allTools: { read: 'All read tools', write: 'All write tools' },
  toolSetting: { off: 'Off', ask: 'Ask first', allow: 'Allow' },
  /** `since`: how long ago the tools shown were read; `null` when there are none. */
  couldntUpdateTools: (why: string, since: string | null) =>
    `Couldn't update the tools: ${why}${since === null ? '' : ` These are from ${since}.`}`,
  toolUnusable: {
    badName:
      "Agents can't use this tool: its name is too long or has characters they don't take.",
    sameName: "Agents can't use this tool: another one has the same name.",
  },
  // The device list (PRD-27).
  devices: 'Devices',
  thisDevice: 'This device',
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
  // The machines dialog (PRD-33).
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
  // A reason a newer core names that this list lacks is not shown.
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
  // One a newer core names that this list lacks is not shown.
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
  trustBuildWarning:
    "The Alweice Hub program running on this machine isn't an official release. It may be damaged, or someone may have replaced it. Connect only if you put it there yourself; otherwise install Alweice Hub on that machine again.",
  removeMachineConfirm: (name: string) =>
    `Remove "${name}"? Alweice Hub on it keeps running and is not uninstalled.`,
  /** Under it when files there have words that are not saved. */
  removeMachineUnsaved: (files: number) =>
    `Unsaved text in ${files} ${files === 1 ? 'file' : 'files'} on this machine will be deleted.`,
  // The steps of adding a machine (and of installing its Hub again), in order.
  addStep: {
    connect: 'Connect',
    system: 'Check the system',
    install: 'Install Alweice Hub',
    hub: 'Connect to Alweice Hub',
  },
  // The plugins dialog (PRD-53). `machine` is a machine's name; this one's is `thisComputer`.
  plugins: 'Plugins',
  thisComputer: 'this computer',
  loadingPlugins: 'Loading plugins…',
  noMarketplaces: 'No marketplaces yet. Add one to see its plugins.',
  pluginsOffline: (machine: string) => `${machine} is offline. Reconnect it in Machines.`,
  pluginsOutdated: (machine: string, version: string) =>
    `${machine} runs Hub ${version}. Update it in Machines to manage its plugins.`,
  searchPlugins: 'Search plugins',
  noPluginsMatch: (query: string) => `No plugins match "${query}".`,
  /** `n`: `null` while it is not known. */
  installedPlugins: (n: number | null) => withCount('Installed', n),
  notInstalledPlugins: (n: number | null) => withCount('Not installed', n),
  outsidePlugins: (n: number | null) => withCount('Outside', n),
  /** An agent's tab under `outsidePlugins`. */
  outsideAgent: (agent: string, n: number | null) => withCount(agent, n),
  noPluginsInstalled: 'No plugins are installed.',
  everyPluginInstalled: 'Every plugin is installed.',
  unknownMarketplace: 'Unknown marketplace',
  /** `n`: `null` while it is not known. */
  marketplaces: (n: number | null) => withCount('Marketplaces', n),
  /** On the button that shows them. */
  marketplaceProblem: 'Problem',
  addMarketplace: 'Add a marketplace',
  marketplacePlaceholder: 'owner/repo or Git address',
  pluginsTrust: 'Only install plugins you trust. They can run programs on this machine.',
  pluginsWhen:
    'Changes apply to conversations you start or resume after this. Running ones may change or lose a plugin that is updated or turned off.',
  /** The switch of a marketplace or a plugin (PRD-67). */
  autoUpdate: 'Auto-update',
  autoUpdateOutdated: (machine: string) =>
    `Update the Hub on ${machine} in Machines to use auto-update.`,
  // Newer versions of the plugins, and the user's own copies (PRD-55).
  checkingForUpdates: 'Checking for updates…',
  /** `when`: how long ago. */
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
  // Moving the user's own copy to the Hub.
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
  /** An agent that has no copy yet and gets the Hub's too. */
  alsoInstalls: (agent: string, version: string | null) =>
    `${agent}: installs ${version ?? 'it'}, on`,
  // One that is there only for the project the page is about.
  onlyThisProject: 'Only this project',
  alsoInstallsOff: (agent: string, version: string | null) =>
    `${agent}: installs ${version ?? 'it'}, off`,
  /** `isInHub`: the Hub has the plugin already. `isOn`: the copy to move is on. */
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
  /** Where the machine's Hub knows about projects (PRD-54). */
  pluginsPerProject:
    'A project can have its own setting: choose the project above the tabs, or type /plugins in a conversation.',
  /** The same where there is no project to choose. */
  pluginsPerProjectTyped: 'A project can have its own setting: type /plugins in a conversation.',
  // One project on the plugins page (PRD-64). `kind`: a kind of agent.
  pluginsProject: 'Project',
  allProjects: 'All projects',
  setForProject: (kind: string) => `${kind}, set for this project`,
  setForThisProject: (kinds: string[]) => `Set for this project: ${kinds.join(', ')}`,
  /** `isOn`: `null` when it is not known. */
  withoutSetting: (agents: { name: string; isOn: boolean | null }[]) => {
    const each = agents.map(
      ({ name, isOn }) => `${name} is ${isOn === null ? 'not known' : isOn ? 'on' : 'off'}`,
    )
    return `Without a setting here: ${each.join(', ')}.`
  },
  pluginBeingRemoved: 'This plugin is being removed.',
  /** On the "i" that tells of them. */
  projectProblems: 'Problems in this project',
  projectProblemsHere: 'Conversations from the Hub still use what you set here.',
  /** Of a kind of agent. `code`: the core's; a newer Hub can have others. */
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
  /** Under a long description. */
  showMore: 'Show more',
  showLess: 'Show less',
  cantInstall: "Can't install",
  pluginNotChecked: 'Not checked yet. The Hub downloads and checks it first.',
  cantInstallNewer: (why: string) => `A newer version can't be installed: ${why}`,
  // Why a newer one cannot be installed, for the above.
  /** `extras`: what else is in it, in the core's words. */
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
  // Why a plugin cannot be installed, or one of an agent's not be moved to the Hub: sentences.
  cantHave: {
    /** `extras`: what else is in it, in the core's words. */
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
    // Of one that is there only for a project.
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
    /** A newer Hub's reason. */
    other: "The Hub can't move this plugin.",
  },
  hasOwnCopy: (agent: string) => `${agent} has its own copy`,
  everyAgentHasOwnCopy: 'Every agent has its own copy. Move one of them to the Hub instead.',
  noAgentCanUse: 'None of your agents can use this plugin now.',
  pluginsNeedAgent: 'Add an agent in Agent settings first.',
  // A plugin in one agent.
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
  // The plugins an agent has beside the Hub's (PRD-64).
  askingOutside: (agent: string) => `Asking ${agent} for its plugins…`,
  noOutsidePlugins: (agent: string) => `${agent} has no plugins outside the Hub.`,
  couldntReadOutside: (agent: string, why: string) => `Couldn't read ${agent}'s plugins: ${why}`,
  // What goes on with a plugin or a marketplace, and why it failed.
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
  // The plugins of a conversation's project (PRD-54). `machine` as above.
  projectPlugins: 'Project plugins',
  /** Of an older Hub, which writes nothing to the project. */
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
  /** Why: the agent, started again, does not have it among its choices. */
  notOfferedNow: "The agent doesn't offer it any more.",
  // Why it cannot be restarted now.
  restartBlock: {
    question: "Answer the agent's question first.",
    working: 'Wait until the agent has finished.',
    queued: 'Messages are still waiting to be sent.',
    background: 'Stop the background tasks first.',
    unsaid: 'Send a message first.',
  },
  // `/reload`, typed when it is not known yet whether it can be restarted, or with more after it.
  cantReloadNow: "This conversation can't be reloaded now.",
  removeTextAfterReload: 'Remove the text after /reload.',
  projectPluginNotSaved: (why: string) => `Couldn't save: ${why}`,
  // Why one cannot be switched for the project.
  projectPluginExcluded: "This project's .agents/plugins.json turns it off.",
  projectPluginUnreadable:
    "Couldn't read this plugin. Remove it in Plugins and install it again.",
  projectPluginNotInstalled: 'Not installed in this agent yet. Turn it on in Plugins first.',
  projectPluginOffInAgent:
    'Turned off inside this agent. Turn it off and on in Plugins to reset it.',

  // The machines in the sidebar (PRD-33).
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
  // Updating the Hubs from the browser (PRD-35): versions, buttons, results, the question before
  // an update, and the wait while this computer's Hub updates.
  noVersion: '—',
  newVersion: (v: string) => `New version ${v}`,
  update: 'Update',
  updateAll: 'Update all',
  updateLocal: 'Update this computer',
  remoteNewer: 'Newer than this computer',
  machineUpdating: 'Updating…',
  machineUpdatingComposer: 'This machine is updating.',
  updateFailed: 'Update failed',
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
  runningConversations: (n: number) =>
    `${n} ${n === 1 ? 'conversation is' : 'conversations are'} running; the update ends ${n === 1 ? 'it' : 'them'}.`,
  /** The transfers between machines an update pauses (PRD-39 decision 15). */
  transfersPause: (n: number) =>
    n === 1
      ? '1 transfer will pause and continue after the update.'
      : `${n} transfers will pause and continue after the update.`,
  localUpdating: 'Updating this computer… The page reloads when Alweice Hub is back.',
  batchRunning: 'Updating…',
  /** Each part only when there is something to say: `Updated 2. Already up to date: 1. Failed: gpu, box.` */
  batchSummary: (done: number, upToDate: number, failed: string[]) =>
    [
      done > 0 ? `Updated ${done}.` : '',
      upToDate > 0 ? `Already up to date: ${upToDate}.` : '',
      failed.length > 0 ? `Failed: ${failed.join(', ')}.` : '',
    ]
      .filter((part) => part !== '')
      .join(' '),
  retry: 'Retry',
  mismatch:
    "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",

  // Agent settings.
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
  // Signing in to an agent's account, in its row (PRD-45).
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
  /** Above the list, as the agent has no row any more. */
  signInAgentRemoved: (name: string) => `${name}: Sign-in failed. This agent was removed.`,
  signInTimedOut: 'Sign-in timed out after 15 minutes.',
  openSignInPage: 'Open sign-in page',
  copyLink: 'Copy link',
  pasteCode: 'Paste code',
  removeAgentRunning: (count: number) => `${count} of them are running and will be ended.`,

  // Sessions: adding one and a conversation.
  sessionId: 'Session ID',
  copy: 'Copy',
  copied: 'Copied',
  copyFailed: "Couldn't copy",
  toolFailed: 'Failed',
  // A running session: writing, stopping, what waits, and the agent's requests.
  send: 'Send',
  stop: 'Stop',
  stopping: 'Stopping…',
  // How much of its context the agent last said it uses, beside Send.
  contextPercent: (n: number) => `Ctx ${n}%`,
  contextTokens: (used: string, size: string) => `${used} / ${size} tokens`,
  couldntStop: (why: string) => `Couldn't stop: ${why}`,
  queued: 'Queued',
  // The button of a queued message that makes the agent read it now, and that at work (PRD-49).
  sendNow: 'Send now',
  sendingNow: 'Sending…',
  couldntSendNow: (why: string) => `Couldn't send now: ${why}`,
  // A message the agent gave back unread but still reads with the next one (PRD-49).
  readWithNext: (agentName: string) => `${agentName} will read this with your next message`,
  // The compact button beside the context meter (PRD-21 decision 22).
  compactConversation: 'Compact conversation',
  compactionBusy: 'A compaction is already queued or running',
  // The command list shown while `/` is typed: a command as `/<name> <args>` (both from the core's
  // list, ADR-21-1), and the list's accessible name.
  slashCommand: (name: string, args: string) => (args ? `/${name} ${args}` : `/${name}`),
  slashCommands: 'Commands',
  // The list `/resume` opens (PRD-48); its other texts are after `newConversation` below.
  earlierConversations: 'Earlier conversations',
  noMatchingEarlier: 'No matching conversations.',
  inSidebar: 'In sidebar',
  // A queued Hub command (PRD-21 decision 22). `label` and `noun` come from the core's command
  // list (ADR-21-1: English data defined once, in the core), so only how they are put together is
  // here.
  queuedCommand: (label: string, args: string) => `${label}: ${args}`,
  cancelQueued: (noun: string) => `Cancel ${noun}`,
  notSent: 'Not sent',
  cancelled: 'Cancelled',
  modelLabel: 'Model',
  effortLabel: 'Effort',
  end: 'End',
  couldntResume: (why: string) => `Couldn't resume: ${why}`,
  exited: (agentName: string, why: string) => `${agentName} exited: ${why}`,
  // Entries in the conversation when a turn ends early.
  interrupted: 'Interrupted.',
  turnError: (message: string) => `This turn failed: ${message}`,
  // The line at the end of a conversation after it was resumed, until the next message (PRD-13).
  resumedNotice: 'Resumed this conversation.',
  removeLiveSessionConfirm: (title: string, agentName: string) =>
    `End and remove "${title}" from Alweice Hub? The agent will be stopped. The conversation stays in ${agentName}'s own history; you can bring it back later with /resume.`,
  removeSessionConfirm: (title: string, agentName: string) =>
    `Remove "${title}" from Alweice Hub? The conversation stays in ${agentName}'s own history; you can bring it back later with /resume.`,

  // Starting a new conversation.
  starting: 'Starting…',
  noAvailableAgents: 'No available agents.',

  // Picking the agent and folder of a conversation.
  fieldAgent: 'Agent',
  fieldWorkingFolder: 'Working folder',
  workingFolderPlaceholder: 'Absolute path',
  // The list of the agent's folders used last, under the working folder (PRD-36).
  recentFolders: 'Recent folders',
  close: 'Close',

  // Folder picker.
  browseFolders: 'Browse folders',
  chooseFolder: 'Choose a folder',
  folderUp: 'Up one folder',
  folderCurrent: 'Current folder',
  folderGo: 'Go',
  folderDrives: 'Drives',
  folderEmpty: 'No folders here.',
  folderOpen: (name: string) => `Open ${name}`,
  folderPick: 'Use this folder',

  // V1 wording for PRD-07; the screens move to these keys one by one.
  untitledConversation: 'New conversation',
  mailFrom: (title: string, agent: string, machine: string) => `From ${title} (${agent}, ${machine})`,
  conversations: 'Conversations',
  needsYou: 'Needs you',
  statusMark: {
    working: 'Working',
    background: 'Background tasks running',
    idle: 'Idle',
    waiting: 'Needs you',
    ended: 'Ended',
    failed: 'Failed',
    done: 'Done',
  },
  // The names of the sidebar's status groups (PRD-19 decision 4): the mark's words, but
  // Background for the background status.
  statusGroup: {
    working: 'Working',
    background: 'Background',
    idle: 'Idle',
    waiting: 'Needs you',
    ended: 'Ended',
    failed: 'Failed',
    done: 'Done',
  },
  /**
   * What runs in the background, by kind: `2 subagents · 1 shell · 1 scheduled` (PRD-19
   * decision 5).
   */
  backgroundDetail: (items: readonly { kind: BackgroundKind }[]) =>
    backgroundWords
      .flatMap(([kind, one, many]) => {
        const n = items.filter((i) => i.kind === kind).length
        return n > 0 ? [counted(n, one, many)] : []
      })
      .join(' · '),
  // The background card above the composer (PRD-20): its open and close button, each piece of
  // work's kind (also its name when it has no description), and how long it has run:
  // `45s`, `3m`, `1h 5m` (PRD-20 decision 7).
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
  startConversation: 'Start conversation',
  lookingForEarlier: 'Looking for earlier conversations…',
  noEarlier: (agentName: string, folder: string) =>
    `No earlier conversations for ${agentName} in ${folder}.`,
  listConversationsFailed: (agentName: string, why: string) =>
    `Couldn't list ${agentName}'s conversations: ${why}`,
  couldntStartConversation: (why: string) => `Couldn't start the conversation: ${why}`,
  agentSettings: 'Agent settings',
  // Names the supported products in a fixed sentence; nothing branches on a kind.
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
  resumingConversation: (agentName: string) =>
    `Resuming… reading the conversation and starting ${agentName}`,
  connectionLost: 'Lost the connection to Alweice Hub. Reconnecting…',
  readingConversation: (agentName: string) => `Reading the conversation from ${agentName}…`,
  conversationEnded: 'This conversation has ended.',
  // Under a conversation that runs but that another Hub started or took over (PRD-57).
  startedElsewhere: 'This conversation was started by another Hub.',
  takeOver: 'Take over',
  couldntTakeOver: (why: string) => `Couldn't take over: ${why}`,
  agentWorking: 'Working…',
  // PRD-21 decision 22: while a compaction runs, and the divider one leaves.
  compacting: 'Compacting conversation…',
  compacted: (trigger: 'manual' | 'auto') => `Conversation compacted · ${trigger}`,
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
  /** The line between two parts of the main area (PRD-42). */
  resizeParts: 'Drag to resize',
  /** The button that opens the files panel, and the panel's name (PRD-37). */
  files: 'Files',
  /** The tab bar's list of every tab (PRD-37). */
  allTabs: 'All tabs',
  /** A tab's menu (PRD-42); the second one in a detached window only. */
  moveToNewWindow: 'Move to new window',
  moveToMainWindow: 'Move to main window',
  /** The browser did not let a tab be moved to a new window. */
  windowBlocked:
    'Your browser blocked the new window. Allow pop-ups for this site, then try again.',
  /** The browser did not let the windows closed with the main one open again. */
  windowsBlocked: (n: number) =>
    `Your browser blocked ${n} ${n === 1 ? 'window' : 'windows'}. Allow pop-ups for this site, then reload.`,
  /** The narrow-screen button that lists the tabs, as a screen reader says it. */
  tabCount: (n: number) => `${n} tabs`,
  /** A file's address whose code no longer works (PRD-37). */
  linkGone: 'This link no longer works.',
  // A file's tab (PRD-37): what it shows besides the file, and the text viewer's controls.
  fileEmpty: 'This file is empty.',
  noPreview: 'No preview for this file.',
  fileGone: 'This file is no longer here.',
  fileUnreadable: 'Cannot read this file.',
  reopenWithEncoding: 'Reopen with encoding',
  wrapLines: 'Wrap lines',
  download: 'Download',
  // Editing a file in its tab (PRD-40): whether it is saved, and why it cannot be edited.
  editSaving: 'Saving…',
  editSaved: 'Saved',
  editNotSaved: 'Not saved',
  editTooBig: 'This file is too big to edit here.',
  editDenied: "You can't edit this file. The Hub has no permission to change it.",
  editUnreadable: (encoding: string) =>
    `Some text can't be read as ${encoding}. Choose the right encoding to edit this file.`,
  editOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to edit its files.`,
  /** The two ways to show a Markdown or html file: laid out, or its text. */
  modeView: 'View',
  modeEdit: 'Edit',
  /** Why the encoding cannot be changed now. */
  editSettleFirst: 'Save or discard your changes first.',
  // Why what was typed is not saved, and what can be done about it.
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
  /** The two sides of the comparison. */
  editMine: 'Mine',
  editOnDisk: 'On disk',
  editMoreLines: (n: number | string) => `${n} more lines`,
  // The files panel (PRD-37).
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
  // Changing files in the panel (PRD-38).
  filesManageOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to manage its files.`,
  downloadTooMany: (n: number) => `Select at most ${n} items to download.`,
  // The tree's menu, the selection and its bar, and the items changed in the tree (PRD-38 S6a).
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
  /** Asked when an item can't go to the trash: the dialog's title. */
  noTrashAsk: "Can't move this to the trash here. Delete it permanently?",
  pasteTooMany: (n: number) => `Select at most ${n} items to paste.`,
  // Cut, copy and paste in the tree (PRD-38 S6b); Copy is `copy`.
  cut: 'Cut',
  paste: 'Paste',
  copyPath: 'Copy path',
  pathsCopied: (n: number) => (n === 1 ? 'Path copied.' : `${n} paths copied.`),
  pathsCopyFailed: (n: number) =>
    n === 1 ? "Couldn't copy the path." : "Couldn't copy the paths.",
  /** Beside the pointer while dragging rows; for a copy it is `copy`. */
  dropMove: 'Move',
  copyingProgress: (i: number, n: number, done: string, total: string) =>
    `Copying ${i} of ${n} · ${done} / ${total}`,
  movingProgress: (i: number, n: number, done: string, total: string) =>
    `Moving ${i} of ${n} · ${done} / ${total}`,
  /** An item done whose name is not known: "Copied 1 item." */
  oneItem: '1 item',
  /** Asked before changing a folder chats work in: the dialog's title. */
  workFoldersAsk: (n: number) =>
    `${counted(n, 'chat works', 'chats work')} in this folder:`,
  workingNow: ' (working now)',
  continue: 'Continue',
  // Pasting what was cut or copied on another machine (PRD-39 S7).
  transferOutdated: (name: string, version: string) =>
    `${name} runs Hub ${version}. Update it in Machines to copy files between machines.`,
  /** Asked when a cut item's machine has no trash for it: the dialog's title. */
  noTrashTitle: (machine: string) => `${machine} can't keep these in the trash.`,
  afterCopying: 'After copying:',
  deleteOriginalsForever: 'Delete originals permanently',
  keepOriginals: 'Keep originals',
  /** An item the panel could not change because the machine did not answer. */
  cantReachShort: "Can't reach this machine.",
  // The transfers between machines, in the files panel (PRD-39 S8).
  transfersButton: (n: number) => (n === 0 ? 'Transfers' : `Transfers ${n}`),
  /** On the button's icon, where three digits do not fit. */
  transfersBadge: (n: number) => (n > 99 ? '99+' : `${n}`),
  transfersTitle: 'Transfers',
  transferName: (name: string, count: number) =>
    count > 1 ? `${name} and ${count - 1} more` : name,
  transferDirection: (from: string, to: string) => `${from} → ${to}`,
  /** Sizes, speed and time left already formatted; `notKnown` for a speed or time not known. */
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
  /** Why an item of a transfer failed, in its Details, beside PRD-38's reasons. */
  reasonChanged: 'changed while copying',
  uploadStopped: 'The upload stopped.',
  // Uploading from this device (PRD-38 S7).
  upload: 'Upload',
  uploadHere: 'Upload here',
  uploadFiles: 'Upload files',
  uploadFolder: 'Upload folder',
  /** The upload under way: which file of how many, its name, and the sizes already formatted. */
  uploadingProgress: (i: number, n: number, name: string, done: string, total: string) =>
    `Uploading ${i} of ${n} · ${name} · ${done} / ${total}`,
  /** A name conflict, asked one at a time: the dialog's title. */
  conflictExists: (name: string) => `${name} already exists here.`,
  replace: 'Replace',
  keepBoth: 'Keep both',
  skip: 'Skip',
  applyToRemaining: 'Apply to the remaining conflicts',
  // The result of a change, at the bottom of the files panel.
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
  /** An item to delete permanently that went to the trash and could not be deleted from it. */
  stillInTrash: 'still in Recently deleted',
  reasonSkippedNew: 'skipped: a new item with this name appeared',
  savedAs: (name: string) => `saved as ${name}`,
  // Recently deleted, in the files panel (PRD-38 C8).
  recentlyDeleted: 'Recently deleted',
  backToFiles: 'Back to files',
  deletedAt: (time: string) => `Deleted ${time}`,
  replacedAt: (time: string) => `Replaced ${time}`,
  restore: 'Restore',
  deleteForever: 'Delete permanently',
  emptyTrash: 'Empty trash',
  /** A trash item whose size the core does not know. */
  sizeUnknown: '…',
  trashEmpty: 'The trash is empty.',
  trashUnreadable: "Can't load the trash.",
  /** The name of a button of one row, telling it from the same button of the others. */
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
  /** What an encoding is called; one not here shows its WHATWG name in capitals. */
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
  // Zooming an image file tab.
  zoomIn: 'Zoom in',
  zoomOut: 'Zoom out',
  zoomFit: 'Fit',
  zoomLevel: (percent: number) => `${percent}%`,
  /** The files panel's machine list, as a screen reader names it. */
  panelMachine: 'Machine',
  // The files panel's main list, which follows the conversations unless pinned.
  pinPanel: 'Pin this panel',
  unpinPanel: 'Unpin and follow the chat',
  newPanel: 'New panel',
  /** The main list's tab on a narrow screen; the others are named by their folder. */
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
  // Keyed by a tool call's kind.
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
    other: 'Use tool',
  },
  toolRunning: 'Running',
  copyEditedCode: 'Copy the edited code',
  copyToolOutput: 'Copy tool output',

  // A picture an agent showed (PRD-24).
  pictureExpired: 'Picture expired',
  pictureUnavailable: 'Picture unavailable',
  pictureEnlarge: 'Enlarge',
  pictureOpenInNewTab: 'Open in new tab',
  // The pictures the user sends with a message (PRD-51).
  pictureNumber: (n: number) => `Picture ${n}`,
  addPictures: 'Add pictures',
  removePicture: 'Remove picture',
  dropPictures: 'Drop pictures here',
  pictureNotOpenable: (name: string) => `${name} is not a picture this browser can open.`,
  tooManyPictures: 'A message can have 5 pictures.',
  couldntAddPicture: (name: string, why: string) => `Couldn't add ${name}: ${why}`,
  removePicturesFirst: 'Remove the pictures and files to run a command.',
  // The files dragged from a file list into a message (PRD-70).
  dropFiles: 'Drop files here',
  removeFile: 'Remove file',
  foldersNotAdded: "Folders can't be added to a message.",
  otherMachineNotAdded: "The agent can't read files on another machine.",
  sentPictureGone: 'This picture is no longer kept.',
  sentPictureFailed: "Couldn't load this picture.",
  diffStat: (added: number, removed: number) => `${added} lines added, ${removed} removed`,
  // The title of the card of the files a turn changed (PRD-11), before its lines added and removed.
  changedFiles: (count: number) => (count === 1 ? '1 file' : `${count} files`),
  openFile: 'Open file',
  // What a to-do tool call changed (PRD-11).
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
  // The Tasks card above the composer (PRD-11): its title, and its open and close button.
  tasks: (done: number, total: number) => `Tasks ${done}/${total}`,
  showTasks: 'Show tasks',
  hideTasks: 'Hide tasks',
  // The summary row of a group of tool calls (PRD-11): what its calls did, without the failed
  // calls, which follow in red.
  groupSummary: (summary: Summary) =>
    summaryWords
      .flatMap(([kind, one, many]) => {
        const n = summary.counts[kind] ?? 0
        return n > 0 ? [counted(n, one, many)] : []
      })
      .join(' · '),
  failedCount: (n: number) => `· ${n} failed`,
  // The agent's thinking while a turn runs (PRD-12): done, still coming, and its open and close
  // button.
  thinking: 'Thinking',
  thinkingNow: 'Thinking…',
  showThinking: 'Show thinking',
  hideThinking: 'Hide thinking',
  // Find in the conversation (PRD-11).
  find: 'Find',
  noResults: 'No results',
  previousMatch: 'Previous match',
  nextMatch: 'Next match',
  closeSearch: 'Close search',
  matchCount: (i: number, n: number) => `${i}/${n}`,
  // The sidebar's pins, folders and view options (PRD-10).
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
  // The agents' quota above the sidebar's footer (PRD-17).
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
  /** A machine's label on its usage blocks: its name, and how it is when not connected. */
  usageMachineLabel: (name: string, state: string | null) =>
    state === null ? name : `${name} · ${state}`,
  // System notifications the service worker shows for the core's pushes (PRD-25). A
  // conversation's notice is titled with the conversation and says what happened, in the
  // sidebar lights' words; the test notice and one the worker cannot read are titled `appName`.
  pushKind: { needs_you: 'Needs you', done: 'Done', failed: 'Failed' },
  // Another machine's conversation (PRD-34) says which machine, after what happened.
  pushKindOn: (kind: string, machine: string) => `${kind} · ${machine}`,
  pushTestBody: 'Notifications are on for this device.',
  pushOtherBody: 'Something changed in Alweice Hub.',
  // A transfer's notice (PRD-39): titled with how it ended or that it is stuck; the body says
  // what went where, then how many failed or why it waits. `localMachine` names this machine.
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
  // A notice about plugins (PRD-67). Another machine's has `pushKindOn` around its title.
  pushPlugins: {
    updated: 'Plugins updated',
    /** `version`: `null` when it has none. `off`: the agents the update turned it off in. */
    plugin: (name: string, version: string | null, off: string[]) =>
      (version === null ? name : `${name} ${version}`) +
      (off.length === 0 ? '' : ` (turned off in ${off.join(', ')})`),
    couldntUpdate: (plugin: string) => `Couldn't update ${plugin}`,
    couldntUpdateMany: (n: number) => `Couldn't update ${n} plugins`,
    couldntUpdateSome: "Couldn't update some plugins",
    couldntCheck: (marketplace: string) => `Couldn't check ${marketplace} for updates`,
    couldntCheckMany: "Couldn't check for updates",
    /** `more`: how many did not fit in the push. */
    list: (names: string[], more: number) =>
      names.join(', ') + (more === 0 ? '' : `, and ${more} more`),
  },
  // Turning notifications on and off on this device (PRD-25 decision 29). Turning on fails with
  // one of the fixed reasons, never the core's or the browser's own words.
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
  // In the device list: each device's state line, and this device's switch or why it can't.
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

  // System prompt of Settings (PRD-65).
  /** Why a request failed when the answer does not say. */
  httpStatus: (status: number) => `HTTP ${status}`,
  systemPrompt: 'System prompt',
  systemPromptOf: (agent: string) => `System prompt of ${agent}`,
  promptsUnreadable: (why: string) => `Couldn't read the system prompts: ${why}`,
  noAgentsHere: 'No agents on this machine yet.',
  openAgents: 'Open Agents',
  /** The two ways to see a prompt. */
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
  /** `count`: how many agents are chosen. */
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

  // Variables of Settings (PRD-68).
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
  /** What a button is called to a screen reader: `Show TOKEN for codex`. */
  variableAction: (action: string, name: string, agent?: string) =>
    `${action} ${name}${agent === undefined ? '' : ` for ${agent}`}`,
  editVariable: 'Edit',
  setOwnVariable: 'Set own value',
  useSharedVariable: 'Use shared',
  deleteVariable: 'Delete',
  /** `agents`: those whose settings have it. */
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
} as const
