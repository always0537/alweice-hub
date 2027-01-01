import { describe, expect, it } from 'vitest'
import type { BackgroundKind } from '../src/api'
import { texts } from '../src/texts'

describe('texts', () => {
  it('push notification texts say what PRD-25 says', () => {
    expect(texts.pushKind).toEqual({ needs_you: 'Needs you', done: 'Done', failed: 'Failed' })
    expect(texts.pushTestBody).toBe('Notifications are on for this device.')
    expect(texts.pushOtherBody).toBe('Something changed in Alweice Hub.')
    expect(texts.pushKindOn('Needs you', 'dev-box')).toBe('Needs you · dev-box')
    expect(texts.appName).toBe('Alweice Hub')
    expect(texts.untitledConversation).toBe('New conversation')
  })

  it('notification switch texts say what PRD-25 says', () => {
    const failed = (reason: string) => texts.notificationsTurnOnFailed(reason)
    const r = texts.notificationsFailReason
    expect(failed(r.browser)).toBe(
      "Couldn't turn on notifications: the browser couldn't subscribe. Try again.",
    )
    expect(failed(r.hub)).toBe("Couldn't turn on notifications: can't reach the Hub. Try again.")
    expect(failed(r.pushService)).toBe(
      "Couldn't turn on notifications: can't reach the push service. Try again.",
    )
    expect(failed(r.serviceUnknown)).toBe(
      "Couldn't turn on notifications: this browser's push service isn't supported. Try again.",
    )
    expect(failed(r.gone)).toBe(
      "Couldn't turn on notifications: the browser's subscription is no longer valid. Try again.",
    )
    expect(texts.notificationsTurnOffFailed).toBe("Couldn't turn off notifications. Try again.")
    expect(texts.notificationsOn).toBe('Notifications on')
    expect(texts.notificationsOff).toBe('Notifications off')
    expect(texts.turnOnNotifications).toBe('Turn on notifications')
    expect(texts.turnOffNotifications).toBe('Turn off')
    expect(texts.turningOnNotifications).toBe('Turning on…')
    expect(texts.notificationsUnsupported).toBe("This browser can't show notifications.")
    expect(texts.notificationsNeedHttps).toBe('Notifications need an HTTPS address.')
    expect(texts.notificationsIosHomeScreen).toBe(
      'On iPhone, tap Share → Add to Home Screen, then open Alweice Hub from your Home Screen to turn on notifications.',
    )
    expect(texts.notificationsBlocked).toBe(
      "Notifications are blocked for this site. Allow them in your browser's site settings, then try again.",
    )
    expect(texts.notificationsStopped).toBe('Notifications stopped on this device.')
  })

  it('sign-in texts say what PRD-45 says', () => {
    expect(texts.signIn).toBe('Sign in')
    expect(texts.signInStarting).toBe('Starting sign-in…')
    expect(texts.signInPaste).toBe('Open the sign-in page, then paste the code it gives you.')
    expect(texts.signInEnter).toBe('Open the sign-in page and enter this code.')
    expect(texts.signInIncomplete).toBe(
      'That code is not complete. Copy all of it and paste it again.',
    )
    expect(texts.signInChecking).toBe('Checking the code…')
    expect(texts.signInDone).toBe('Signed in.')
    const r = texts.signInReason
    expect(texts.signInFailed(r.code_not_accepted)).toBe(
      'Sign-in failed. The code was not accepted.',
    )
    expect(texts.signInFailed(r.lost)).toBe(
      'Sign-in failed. The connection to this machine was lost.',
    )
    expect(texts.signInFailed(r.restarted)).toBe('Sign-in failed. The Hub was restarted.')
    expect(texts.signInFailed(r.no_link)).toBe('Sign-in failed. The agent gave no sign-in link.')
    expect(texts.signInFailed(r.stopped)).toBe("Sign-in failed. The agent's sign-in stopped.")
    expect(texts.signInAgentRemoved('work')).toBe(
      'work: Sign-in failed. This agent was removed.',
    )
    expect(texts.signInTimedOut).toBe('Sign-in timed out after 15 minutes.')
    expect(texts.openSignInPage).toBe('Open sign-in page')
    expect(texts.copyLink).toBe('Copy link')
    expect(texts.copyCode).toBe('Copy code')
    expect(texts.pasteCode).toBe('Paste code')
    expect(texts.continue).toBe('Continue')
    expect(texts.cancel).toBe('Cancel')
    expect(texts.tryAgain).toBe('Try again')
  })

  it('plugin texts say what PRD-53 says', () => {
    expect(texts.plugins).toBe('Plugins')
    expect(texts.installPlugin).toBe('Install')
    expect([texts.showMore, texts.showLess]).toEqual(['Show more', 'Show less'])
    expect(texts.addMarketplace).toBe('Add a marketplace')
    expect(texts.marketplacePlaceholder).toBe('owner/repo or Git address')
    expect(texts.pluginsTrust).toBe(
      'Only install plugins you trust. They can run programs on this machine.',
    )
    expect(texts.pluginsWhen).toBe(
      'Changes apply to conversations you start or resume after this. Running ones may change or lose a plugin that is updated or turned off.',
    )
    expect(texts.pluginsPerProject).toBe(
      'A project can have its own setting: choose the project above the tabs, or type /plugins in a conversation.',
    )
    expect(texts.pluginDownloadFailed('box')).toBe(
      "Couldn't download it. Check the address, and that Git on box can read this repository.",
    )
    expect(texts.marketplaceHasSecret('box')).toBe(
      'Remove the password or token from the address. Sign in to Git on box instead.',
    )
    expect(texts.pluginsOffline('box')).toBe('box is offline. Reconnect it in Machines.')
    expect(texts.pluginsOutdated('box', '0.8.0')).toBe(
      'box runs Hub 0.8.0. Update it in Machines to manage its plugins.',
    )
    expect(texts.removeMarketplaceConfirm('qa', 'box')).toBe('Remove "qa" from box?')
    expect(texts.removePluginConfirm('jira', 'box')).toBe(
      'Remove "jira" from every agent on box?',
    )
    expect(texts.pluginJob).toEqual({
      waiting: 'Waiting…',
      downloading: 'Downloading…',
      installing: 'Installing…',
      updating: 'Updating…',
      moving: 'Moving…',
      removing: 'Removing…',
    })
  })

  it('project plugin texts say what PRD-54 says', () => {
    expect(texts.projectPlugins).toBe('Project plugins')
    expect(texts.projectPluginsScope).toBe(
      'Only for conversations in Alweice Hub. Nothing is written to the project.',
    )
    expect(texts.projectPluginsOutside).toBe("Plugins installed outside the Hub aren't shown here.")
    expect(texts.noProjectPlugins(texts.thisComputer)).toBe(
      'No plugins are installed from the Hub on this computer.',
    )
    expect(texts.openPlugins).toBe('Open Plugins')
    expect(texts.projectUnknown('boom')).toBe(
      "Couldn't tell which project this folder belongs to: boom",
    )
    expect(texts.projectPluginDefault).toBe('Default')
    expect(texts.projectPluginSet).toBe('Set for this project')
    expect(texts.projectPluginUseDefault).toBe('Use default')
    expect(texts.projectPluginNotSaved('boom')).toBe("Couldn't save: boom")
    expect(texts.restartToUse).toBe('Restart this conversation to use the change.')
    expect(texts.restartConversation).toBe('Restart conversation')
    expect(texts.restarting).toBe('Restarting…')
    expect(texts.couldntRestart('boom')).toBe("Couldn't restart: boom")
    expect(texts.couldntKeepMode('Plan', 'boom')).toBe(
      "Restarted, but couldn't set the mode back to Plan: boom",
    )
    expect(texts.couldntKeepModel('Opus', 'boom')).toBe(
      "Restarted, but couldn't set the model back to Opus: boom",
    )
    expect(texts.couldntKeepEffort('High', 'boom')).toBe(
      "Restarted, but couldn't set the effort back to High: boom",
    )
    expect(texts.restartBlock).toEqual({
      question: "Answer the agent's question first.",
      working: 'Wait until the agent has finished.',
      queued: 'Messages are still waiting to be sent.',
      background: 'Stop the background tasks first.',
      unsaid: 'Send a message first.',
    })
    expect(texts.cantReloadNow).toBe("This conversation can't be reloaded now.")
    expect(texts.removeTextAfterReload).toBe('Remove the text after /reload.')
    expect(texts.projectPluginExcluded).toBe("This project's .agents/plugins.json turns it off.")
    expect(texts.projectPluginUnreadable).toBe(
      "Couldn't read this plugin. Remove it in Plugins and install it again.",
    )
    expect(texts.projectPluginNotInstalled).toBe(
      'Not installed in this agent yet. Turn it on in Plugins first.',
    )
    expect(texts.projectPluginOffInAgent).toBe(
      'Turned off inside this agent. Turn it off and on in Plugins to reset it.',
    )
  })

  it('editing texts say what PRD-40 says', () => {
    expect(texts.editSaving).toBe('Saving…')
    expect(texts.editSaved).toBe('Saved')
    expect(texts.editNotSaved).toBe('Not saved')
    expect(texts.undo).toBe('Undo')
    expect([texts.modeView, texts.modeEdit]).toEqual(['View', 'Edit'])
    expect(texts.editTooBig).toBe('This file is too big to edit here.')
    expect(texts.editDenied).toBe(
      "You can't edit this file. The Hub has no permission to change it.",
    )
    expect(texts.lockHub).toBe('Hub needs this folder.')
    expect(texts.lockTrash).toBe('Use Recently deleted to manage the trash.')
    expect(texts.editUnreadable('UTF-8')).toBe(
      "Some text can't be read as UTF-8. Choose the right encoding to edit this file.",
    )
    expect(texts.reopenWithEncoding).toBe('Reopen with encoding')
    expect(texts.editSettleFirst).toBe('Save or discard your changes first.')
    expect(texts.editOutdated('box', '0.8.0')).toBe(
      'box runs Hub 0.8.0. Update it in Machines to edit its files.',
    )
  })

  it('texts about edits not saved say what PRD-40 says', () => {
    expect(texts.editChanged).toBe('This file was changed while you were editing.')
    expect(texts.editDeleted).toBe('This file was deleted or moved while you were editing.')
    expect(texts.editOffline('box')).toBe(
      'box is offline. Your text is kept in this browser and will be saved when it is back.',
    )
    expect(texts.editNoHub).toBe(
      "Can't reach Alweice Hub. Your text is kept in this browser and will be saved when it is back.",
    )
    expect(texts.editIncompatible).toBe(
      "This machine's Alweice Hub version doesn't match this one. Your text is kept in this browser.",
    )
    expect(texts.editUnencodable('Big5', '😀')).toBe('Big5 can\'t store "😀".')
    expect(texts.editFailed(texts.reasonInUse)).toBe('Could not save: in use by another program')
    expect(texts.reasonDenied).toBe('permission denied')
    expect(texts.reasonDiskFull).toBe('disk is full')
    expect(texts.reasonUnknown).toBe('something went wrong')
    expect(texts.editCannotKeep).toBe(
      "Not saved. This browser can't keep your text, so don't close this page.",
    )
    expect(texts.editCompare).toBe('Compare')
    expect(texts.editBack).toBe('Back to editing')
    expect(texts.editMine).toBe('Mine')
    expect(texts.editOnDisk).toBe('On disk')
    expect(texts.editMoreLines(3)).toBe('3 more lines')
    expect(texts.editKeepMine).toBe('Keep mine')
    expect(texts.editUseTheirs).toBe('Use theirs')
    expect(texts.editSaveAgain).toBe('Save it again')
    expect(texts.editDiscard).toBe('Discard')
    expect(texts.editConvert).toBe('Convert to UTF-8')
    expect(texts.tryAgain).toBe('Try again')
  })

  it('new texts say what PRD-07 says', () => {
    const plain = {
      untitledConversation: 'New conversation',
      conversations: 'Conversations',
      needsYou: 'Needs you',
      newConversation: 'New conversation',
      start: 'Start',
      lookingForEarlier: 'Looking for earlier conversations…',
      earlierConversations: 'Earlier conversations',
      noMatchingEarlier: 'No matching conversations.',
      inSidebar: 'In sidebar',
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
      sendAnswers: 'Send answers',
      permissionMode: 'Permission mode',
      resumeConversation: 'Resume conversation',
      connectionLost: 'Lost the connection to Alweice Hub. Reconnecting…',
      conversationEnded: 'This conversation has ended.',
      agentWorking: 'Working…',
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
      openConversationList: 'Open conversation list',
      conversationDetails: 'Conversation details',
      settings: 'Settings',
      agents: 'Agents',
      theme: 'Theme',
      notifications: 'Notifications',
      fingerprintUnlock: 'Fingerprint unlock',
      justNow: 'just now',
      yesterday: 'yesterday',
      emptyNoAgentsTitle: 'No agents registered yet',
      emptyNoAgentsHint:
        'Add the agents on this machine in Agent settings, then start a conversation.',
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
      toolRunning: 'Running',
      copyEditedCode: 'Copy the edited code',
      copyToolOutput: 'Copy tool output',
      pictureExpired: 'Picture expired',
      pictureUnavailable: 'Picture unavailable',
      pictureEnlarge: 'Enlarge',
      pictureOpenInNewTab: 'Open in new tab',
    }
    for (const [key, value] of Object.entries(plain)) {
      expect(texts[key as keyof typeof texts], key).toBe(value)
    }

    expect(texts.statusMark).toEqual({
      working: 'Working',
      background: 'Background tasks running',
      idle: 'Idle',
      waiting: 'Needs you',
      waitingLead: 'Waiting for lead',
      ended: 'Ended',
      failed: 'Failed',
      done: 'Done',
    })
    expect(texts.statusGroup).toEqual({
      working: 'Working',
      background: 'Background',
      idle: 'Idle',
      waiting: 'Needs you',
      ended: 'Ended',
      failed: 'Failed',
      done: 'Done',
    })
    const { waitingLead: _, ...grouped } = texts.statusMark
    expect(texts.statusGroup).toEqual({ ...grouped, background: 'Background' })
    expect(texts.themeName).toEqual({ monokai: 'Dark', light: 'Light' })
    expect(texts.toolVerb).toEqual({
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
    })

    expect(texts.newConversationIn('/w')).toBe('New conversation in /w')
    expect(texts.noEarlier('work', '/w')).toBe('No earlier conversations for work in /w.')
    expect(texts.listConversationsFailed('work', 'boom')).toBe(
      "Couldn't list work's conversations: boom",
    )
    expect(texts.couldntStartConversation('boom')).toBe("Couldn't start the conversation: boom")
    expect(texts.removeAgentConfirm('work', '/c')).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /c is left alone.',
    )
    expect(texts.removeAgentConversations(3)).toBe(
      'Its 3 conversation(s) will also be removed from the list.',
    )
    expect(texts.settingRejected('boom')).toBe("The agent didn't accept this setting: boom")
    expect(texts.resumingConversation('work')).toBe(
      'Resuming… reading the conversation and starting work',
    )
    expect(texts.readingConversation('work')).toBe('Reading the conversation from work…')
    expect(texts.deleteConversation('Fix it')).toBe('Delete “Fix it”')
    expect(texts.minutesAgo(5)).toBe('5m ago')
    expect(texts.hoursAgo(2)).toBe('2h ago')
    expect(texts.diffStat(3, 1)).toBe('3 lines added, 1 removed')
    expect(texts.changedFiles(1)).toBe('1 file')
    expect(texts.changedFiles(3)).toBe('3 files')
  })

  it('summary rows say what PRD-11 says', () => {
    const summary = (over: Record<string, unknown>) => ({
      counts: {},
      failed: 0,
      ...over,
    })
    expect(texts.groupSummary(summary({ counts: { edits: 2, commands: 3, reads: 4 } }))).toBe(
      '2 edits · 3 commands · 4 reads',
    )
    expect(texts.groupSummary(summary({ counts: { edits: 1 } }))).toBe('1 edit')
    const every = {
      tools: 1,
      taskUpdates: 2,
      skills: 1,
      agents: 2,
      fetches: 1,
      webSearches: 2,
      searches: 1,
      reads: 2,
      commands: 1,
      moves: 2,
      deletions: 1,
      edits: 2,
    }
    expect(texts.groupSummary(summary({ counts: every }))).toBe(
      '2 edits · 1 deletion · 2 moves · 1 command · 2 reads · 1 search · 2 web searches · ' +
        '1 fetch · 2 agents · 1 skill · 2 task updates · 1 tool',
    )
    const ones = Object.fromEntries(Object.keys(every).map((k) => [k, 1]))
    const twos = Object.fromEntries(Object.keys(every).map((k) => [k, 2]))
    expect(texts.groupSummary(summary({ counts: ones }))).toBe(
      '1 edit · 1 deletion · 1 move · 1 command · 1 read · 1 search · 1 web search · 1 fetch · ' +
        '1 agent · 1 skill · 1 task update · 1 tool',
    )
    expect(texts.groupSummary(summary({ counts: twos }))).toBe(
      '2 edits · 2 deletions · 2 moves · 2 commands · 2 reads · 2 searches · 2 web searches · ' +
        '2 fetches · 2 agents · 2 skills · 2 task updates · 2 tools',
    )
    expect(texts.groupSummary(summary({ counts: { commands: 1 }, failed: 1 }))).toBe('1 command')
    expect(texts.failedCount(1)).toBe('· 1 failed')
    expect(texts.failedCount(2)).toBe('· 2 failed')
  })

  it('keeps every older text still in use as it was', () => {
    const plain = {
      appName: 'Alweice Hub',
      loading: 'Loading…',
      noPassword: 'Set a password first: run alweice-hub password set in a terminal.',
      passwordLabel: 'Password',
      signIn: 'Sign in',
      signOut: 'Sign out',
      signedOut: 'Signed out. Please sign in again.',
      unreachable: "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
      retry: 'Retry',
      mismatch: "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",
      detectedClis: 'Detected CLIs',
      columnName: 'Name',
      columnType: 'Type',
      columnStatus: 'Status',
      defaultSuffix: ' (default)',
      refresh: 'Refresh',
      rename: 'Rename',
      remove: 'Remove',
      save: 'Save',
      cancel: 'Cancel',
      add: 'Add',
      scanAgain: 'Scan again',
      fieldType: 'Type',
      fieldName: 'Name',
      suggestions: 'Suggestions',
      sessionId: 'Session ID',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: "Couldn't copy",
      toolFailed: 'Failed',
      send: 'Send',
      stop: 'Stop',
      stopping: 'Stopping…',
      queued: 'Queued',
      sendNow: 'Send now',
      sendingNow: 'Sending…',
      notSent: 'Not sent',
      cancelled: 'Cancelled',
      modelLabel: 'Model',
      end: 'End',
      interrupted: 'Interrupted.',
      starting: 'Starting…',
      noAvailableAgents: 'No available agents.',
      fieldAgentOrTerminal: 'Agent or terminal',
      fieldWorkingFolder: 'Working folder',
      workingFolderPlaceholder: 'Absolute path',
      recentFolders: 'Recent folders',
      close: 'Close',
    }
    for (const [key, value] of Object.entries(plain)) {
      expect(texts[key as keyof typeof texts], key).toBe(value)
    }
    expect(texts.status).toEqual({
      ok: 'Ready',
      not_signed_in: 'Not signed in',
      cli_not_found: 'CLI not found',
      dir_missing: 'Folder missing',
    })
    expect(texts.removeAgentRunning(1)).toBe('1 of them are running and will be ended.')
    expect(texts.couldntStop('x')).toBe("Couldn't stop: x")
    expect(texts.contextPercent(42)).toBe('Ctx 42%')
    expect(texts.couldntResume('x')).toBe("Couldn't resume: x")
    expect(texts.exited('work', 'x')).toBe('work exited: x')
    expect(texts.turnError('x')).toBe('This turn failed: x')
    expect(texts.removeLiveSessionConfirm('T', 'work')).toBe(
      'End and remove "T" from Alweice Hub? The agent will be stopped. The conversation stays in work\'s own history; you can bring it back later with /resume.',
    )
    expect(texts.removeSessionConfirm('T', 'work')).toBe(
      'Remove "T" from Alweice Hub? The conversation stays in work\'s own history; you can bring it back later with /resume.',
    )
  })

  it('PRD-22 texts', () => {
    expect(texts.usageCurrent).toBe('Current')
  })

  it('PRD-34 usage texts', () => {
    expect(texts.usageOffline).toBe('Offline')
    expect(texts.usageIncompatible).toBe('Incompatible')
    expect(texts.usageMachineLabel('dev-box', texts.usageOffline)).toBe('dev-box · Offline')
    expect(texts.usageMachineLabel('gpu', texts.usageIncompatible)).toBe('gpu · Incompatible')
    expect(texts.usageMachineLabel('dev-box', null)).toBe('dev-box')
  })

  it('lock texts say what PRD-27 says', () => {
    expect(texts.lockNow).toBe('Lock now')
    expect(texts.lockedTitle).toBe('Alweice Hub is locked')
    expect(texts.usePasswordInstead).toBe('Use password instead')
    expect(texts.unlock).toBe('Unlock')
    expect(texts.tooManyWrongPasswords).toBe("Too many wrong passwords. You've been signed out.")
    expect(texts.lockUnreachable).toBe("Can't reach the Hub. Retrying…")
    expect(texts.conversationGone).toBe('That conversation no longer exists.')
  })

  it('fingerprint unlock texts say what PRD-27 says', () => {
    expect(texts.passkeyPromptTitle).toBe('Unlock with fingerprint or face next time?')
    expect(texts.passkeySetUp).toBe('Set up')
    expect(texts.passkeyNotNow).toBe('Not now')
    expect(texts.passkeyPasswordTitle).toBe('Enter your password to set up fingerprint unlock')
    expect(texts.passkeySetupFailed).toBe("Couldn't set up fingerprint unlock. Try again.")
    expect(texts.passkeyCheckFailed).toBe("Couldn't verify it's you. Try again or use your password.")
  })

  it('device list texts say what PRD-27 says', () => {
    expect(texts.devices).toBe('Devices')
    expect(texts.thisDevice).toBe('This device')
    expect(texts.deviceState).toEqual({ in_use: 'In use', locked: 'Locked' })
    expect(texts.lastUsed('5m ago')).toBe('Last used 5m ago')
    expect(texts.lastUsedNever).toBe('Last used: no record yet')
    expect(texts.fingerprintOn).toBe('Fingerprint on')
    expect(texts.fingerprintOff).toBe('Fingerprint off')
    expect(texts.loadingDevices).toBe('Loading devices…')
    expect(texts.devicesLoadFailed).toBe("Couldn't load devices. Try again.")
    expect(texts.removeDeviceConfirm('Desk')).toBe('Remove "Desk"? It will be signed out.')
    expect(texts.removeDeviceFailed('Desk')).toBe('Couldn\'t remove "Desk". Try again.')
    expect(texts.deviceAlreadySignedOut('Desk')).toBe('"Desk" is already signed out.')
    expect(texts.renameDeviceFailed).toBe("Couldn't rename this device. Try again.")
    expect(texts.setUpFingerprint).toBe('Set up fingerprint')
    expect(texts.passkeyNeedsHttps).toBe('Fingerprint unlock needs an HTTPS address.')
    expect(texts.passkeyUseLocalhost('7800')).toBe(
      'Fingerprint unlock works at http://localhost:7800. Open the Hub there to set it up.',
    )
    expect(texts.passkeyNeedsHostname).toBe(
      'Fingerprint unlock needs a web address with a name, not an IP address.',
    )
    expect(texts.remove).toBe('Remove')
    expect(texts.cancel).toBe('Cancel')
  })

  it('compaction texts say what PRD-21 says', () => {
    expect(texts.compacting).toBe('Compacting conversation…')
    expect(texts.compacted('manual')).toBe('Conversation compacted · manual')
    expect(texts.compacted('auto')).toBe('Conversation compacted · auto')
    expect(texts.compacted('hub')).toBe('Conversation compacted · auto by the Hub')
  })

  it('command entry texts say what PRD-21 says', () => {
    expect(texts.compactConversation).toBe('Compact conversation')
    expect(texts.compactionBusy).toBe('A compaction is already queued or running')
    expect(texts.queuedCommand('Compact', 'keep x')).toBe('Compact: keep x')
    expect(texts.cancelQueued('compaction')).toBe('Cancel compaction')
    expect(texts.slashCommand('compact', '[instructions]')).toBe('/compact [instructions]')
    expect(texts.slashCommand('plan', '')).toBe('/plan')
  })

  it('backgroundDetail', () => {
    const of = (...kinds: BackgroundKind[]) =>
      texts.backgroundDetail(kinds.map((kind) => ({ kind })))
    expect(of('subagent')).toBe('1 subagent')
    expect(of('subagent', 'subagent')).toBe('2 subagents')
    expect(of('shell')).toBe('1 shell')
    expect(of('shell', 'shell')).toBe('2 shells')
    expect(of('monitor')).toBe('1 monitor')
    expect(of('monitor', 'monitor')).toBe('2 monitors')
    expect(of('scheduled')).toBe('1 scheduled')
    expect(of('scheduled', 'scheduled', 'scheduled')).toBe('3 scheduled')
    expect(of('scheduled', 'shell', 'subagent', 'subagent')).toBe(
      '2 subagents \u00b7 1 shell \u00b7 1 scheduled',
    )
    expect(of('monitor', 'shell')).toBe('1 shell · 1 monitor')
    expect(of()).toBe('')
  })

  it('background card texts say what PRD-20 says', () => {
    expect(texts.showBackground).toBe('Show background tasks')
    expect(texts.hideBackground).toBe('Hide background tasks')
    expect(texts.backgroundKind).toEqual({
      subagent: 'subagent',
      shell: 'shell',
      monitor: 'monitor',
      scheduled: 'scheduled',
    })
  })

  it('elapsed time', () => {
    const cases: [number, string][] = [
      [-5000, '0s'],
      [0, '0s'],
      [45_000, '45s'],
      [59_999, '59s'],
      [60_000, '1m'],
      [3_599_999, '59m'],
      [3_600_000, '1h 0m'],
      [3_900_000, '1h 5m'],
      [90_060_000, '25h 1m'],
    ]
    for (const [ms, shown] of cases) expect(texts.elapsed(ms), String(ms)).toBe(shown)
  })
})

describe('other machines (PRD-33)', () => {
  it('read-only and unreachable texts say what PRD-33 says', () => {
    expect(texts.machineOfflineComposer).toBe('This machine is offline.')
    expect(texts.machineOfflineConversation).toBe(
      "This machine is offline. You'll see this conversation once it's connected again.",
    )
    expect(texts.machineIncompatibleComposer).toBe(
      "This machine's Alweice Hub version doesn't match this one.",
    )
    expect(texts.machineUnreachable).toBe("Can't reach this machine.")
  })

  it('machine sidebar texts say what PRD33-S8 says', () => {
    expect(texts.localMachine).toBe('This computer')
    expect(texts.machineIncompatible('0.8.0', '0.9.0')).toBe(
      "Version doesn't match: this Hub 0.8.0, the machine 0.9.0",
    )
    expect(texts.noReadyAgentOnMachine).toBe(
      'No agent is ready on this machine. Install an agent CLI on it, then register it here and sign in.',
    )
    expect(texts.registerAgent).toBe('Register agent')
    expect(texts.collapseMachine('gpu')).toBe('Collapse gpu')
    expect(texts.expandMachine('gpu')).toBe('Expand gpu')
    expect(texts.newConversationOn('gpu')).toBe('New conversation on gpu')
  })
})

describe('updating the Hubs (PRD-35)', () => {
  it('update texts say what PRD35-S5 says', () => {
    expect(texts.noVersion).toBe('—')
    expect(texts.newVersion('0.9.0')).toBe('New version 0.9.0')
    expect(texts.update).toBe('Update')
    expect(texts.updateAll).toBe('Update all')
    expect(texts.updateLocal).toBe('Update this computer')
    expect(texts.remoteNewer).toBe('Newer than this computer')
    expect(texts.machineUpdating).toBe('Updating…')
    expect(texts.machineUpdatingComposer).toBe('This machine is updating.')
    expect(texts.updateFailed).toBe('Update failed')
    expect(texts.localUpdateFailed).toBe("Couldn't update this computer")
    expect(texts.upToDate).toBe('Already up to date')
    expect(texts.upToDateStillIncompatible).toBe(
      "Already on the latest release, but its version still doesn't match this one.",
    )
    expect(texts.updatedTo('0.9.0')).toBe('Updated to 0.9.0')
    expect(texts.localUpdatedTo('0.9.0')).toBe('This computer was updated to 0.9.0')
    expect(texts.localUpdatedToast('0.9.0')).toBe('This computer was updated to 0.9.0')
    expect(texts.updateRunning).toBe('An update is running. Wait for it to finish.')
    expect(texts.updateMachineOffline).toBe('This machine is offline.')
    expect(texts.nothingToUpdate).toBe('Nothing to update.')
    expect(texts.waitForRemoteUpdates).toBe('Wait until the machines that are updating finish.')
    expect(texts.waitForLocalUpdate).toBe('Wait until this computer finishes updating.')
    expect(texts.updateConfirmTitle).toBe('Update Alweice Hub')
    expect(texts.updateRestarts('gpu')).toBe('Alweice Hub on gpu restarts.')
    expect(texts.localRestarts).toBe(
      'This page loses its connection until Alweice Hub on this computer is back.',
    )
    expect(texts.localFirst('0.9.0')).toBe('This computer is updated to 0.9.0 first.')
    expect(texts.runningConversations(1)).toBe(
      '1 conversation is running; the update ends it.',
    )
    expect(texts.runningConversations(3)).toBe(
      '3 conversations are running; the update ends them.',
    )
    expect(texts.localUpdating).toBe(
      'Updating this computer… The page reloads when Alweice Hub is back.',
    )
    expect(texts.batchRunning).toBe('Updating…')
    expect(texts.batchSummary(2, 1, ['gpu', 'box'], [])).toBe(
      'Updated 2. Already up to date: 1. Failed: gpu, box.',
    )
    expect(texts.batchSummary(2, 0, [], [])).toBe('Updated 2.')
    expect(texts.batchSummary(0, 1, ['gpu'], [])).toBe('Already up to date: 1. Failed: gpu.')
    expect(texts.batchSummary(1, 0, [], ['gpu', 'box'])).toBe('Updated 1. Canceled: gpu, box.')
  })

  it('the words of a gentle update (PRD-78)', () => {
    expect(texts.updateNow).toBe('Update now')
    expect(texts.waitingForMachine('gpu')).toBe('Waiting for gpu to finish updating')
    expect(texts.waitingToUpdate).toBe('Waiting to update')
    expect(texts.workingConversations(2)).toBe(
      '2 conversations are working. The Hub asks them to stop first, and they continue after the update.',
    )
  })
})

describe('the files panel (PRD-38)', () => {
  it('the work-folder question counts one chat and several', () => {
    expect(texts.workFoldersAsk(1)).toBe('1 chat works in this folder:')
    expect(texts.workFoldersAsk(2)).toBe('2 chats work in this folder:')
  })
})
