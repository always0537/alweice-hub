import { describe, expect, it } from 'vitest'
import { texts } from '../src/texts'

describe('texts', () => {
  it('new texts say what PRD-07 says', () => {
    const plain = {
      untitledConversation: 'New conversation',
      conversations: 'Conversations',
      needsYou: 'Needs you',
      newConversation: 'New conversation',
      startConversation: 'Start conversation',
      addConversation: 'Add conversation',
      conversationField: 'Conversation',
      lookingForEarlier: 'Looking for earlier conversations…',
      agentSettings: 'Agent settings',
      noAgentFound:
        'No supported agent was found on this machine (Claude Code, Antigravity CLI). Install one, then scan again.',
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
      messagePlaceholderBusy: 'The agent is still working; a message sent now is queued',
      messageHint: 'Enter to send, Shift + Enter for a new line',
      searchConversations: 'Search title, folder, agent',
      clearSearch: 'Clear search',
      noMatching: 'No matching conversations',
      hideSidebar: 'Hide sidebar',
      showSidebar: 'Show sidebar',
      resizeSidebar: 'Drag to resize, double-click to reset',
      colorTheme: 'Color theme',
      openConversationList: 'Open conversation list',
      conversationDetails: 'Conversation details',
      done: 'Done',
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
    }
    for (const [key, value] of Object.entries(plain)) {
      expect(texts[key as keyof typeof texts], key).toBe(value)
    }

    expect(texts.statusMark).toEqual({
      working: 'Working',
      idle: 'Idle',
      waiting: 'Needs you',
      ended: 'Ended',
      failed: 'Failed',
      done: 'Done',
    })
    expect(texts.themeName).toEqual({ monokai: 'Monokai', light: 'Light' })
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

  it('to-do changes say what PRD-11 says', () => {
    expect(texts.todoCreated(5)).toBe('Created 5 tasks')
    expect(texts.todoCreated(1)).toBe('Created 1 task')
    expect(texts.todoAdded('A')).toBe('Added: A')
    expect(texts.todoStarted('A')).toBe('Started: A')
    expect(texts.todoCompleted('A')).toBe('Completed: A')
    expect(texts.todoRemoved('A')).toBe('Removed: A')
    expect(
      texts.todoMany([
        texts.todoManyCompleted(2),
        texts.todoManyStarted(1),
        texts.todoManyAdded(1),
        texts.todoManyRemoved(3),
      ]),
    ).toBe('Tasks: 2 completed · 1 started · 1 added · 3 removed')
    expect(texts.todoUnchanged).toBe('Tasks unchanged')
    expect(texts.todoChecked).toBe('Checked tasks')
  })

  it('the Tasks card says what PRD-11 says', () => {
    expect(texts.tasks(3, 7)).toBe('Tasks 3/7')
    expect(texts.showTasks).toBe('Show tasks')
    expect(texts.hideTasks).toBe('Hide tasks')
  })

  it('summary rows say what PRD-11 says', () => {
    const summary = (over: Record<string, unknown>) => ({
      counts: {},
      requests: 0,
      messages: 0,
      failed: 0,
      ...over,
    })
    expect(texts.turnSummary(summary({ counts: { edits: 2, commands: 3, reads: 4 } }))).toBe(
      '2 edits · 3 commands · 4 reads',
    )
    expect(texts.turnSummary(summary({ counts: { edits: 1 } }))).toBe('1 edit')
    // Every kind, in order, singular and plural.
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
    expect(texts.turnSummary(summary({ counts: every, requests: 1, messages: 1 }))).toBe(
      '2 edits · 1 deletion · 2 moves · 1 command · 2 reads · 1 search · 2 web searches · ' +
        '1 fetch · 2 agents · 1 skill · 2 task updates · 1 tool · 1 request · 1 message',
    )
    const ones = Object.fromEntries(Object.keys(every).map((k) => [k, 1]))
    const twos = Object.fromEntries(Object.keys(every).map((k) => [k, 2]))
    expect(texts.turnSummary(summary({ counts: ones }))).toBe(
      '1 edit · 1 deletion · 1 move · 1 command · 1 read · 1 search · 1 web search · 1 fetch · ' +
        '1 agent · 1 skill · 1 task update · 1 tool',
    )
    expect(texts.turnSummary(summary({ counts: twos, requests: 2, messages: 2 }))).toBe(
      '2 edits · 2 deletions · 2 moves · 2 commands · 2 reads · 2 searches · 2 web searches · ' +
        '2 fetches · 2 agents · 2 skills · 2 task updates · 2 tools · 2 requests · 2 messages',
    )
    expect(texts.turnSummary(summary({ counts: { edits: 2 }, requests: 1, messages: 3 }))).toBe(
      '2 edits · 1 request · 3 messages',
    )
    expect(texts.turnSummary(summary({ messages: 3 }))).toBe('3 messages')
    expect(texts.turnSummary(summary({ requests: 1 }))).toBe('1 request')
    // The failed calls are a part of their own, the same for one or more.
    expect(texts.turnSummary(summary({ counts: { commands: 1 }, failed: 1 }))).toBe('1 command')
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
      notSent: 'Not sent',
      cancelled: 'Cancelled',
      modelLabel: 'Model',
      end: 'End',
      interrupted: 'Interrupted.',
      starting: 'Starting…',
      noAvailableAgents: 'No available agents.',
      fieldAgent: 'Agent',
      fieldWorkingFolder: 'Working folder',
      workingFolderPlaceholder: 'Absolute path',
      added: 'Added',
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
    expect(texts.couldntResume('x')).toBe("Couldn't resume: x")
    expect(texts.exited('work', 'x')).toBe('work exited: x')
    expect(texts.turnError('x')).toBe('This turn failed: x')
    expect(texts.removeLiveSessionConfirm('T', 'work')).toBe(
      'End and remove "T" from Alweice Hub? The agent will be stopped. The conversation stays in work\'s own history; you can add it back later.',
    )
    expect(texts.removeSessionConfirm('T', 'work')).toBe(
      'Remove "T" from Alweice Hub? The conversation stays in work\'s own history; you can add it back later.',
    )
  })

  it('drops the texts of the old agent page and dialogs', () => {
    for (const key of [
      'agentsTitle',
      'unknownVersion',
      'noCliFound',
      'noAgents',
      'columnFolder',
      'addAgent',
      'fieldFolder',
      'folderPlaceholder',
      'removeConfirm',
      'removeAgentSessions',
      'addExisting',
      'newSession',
      'start',
      'couldntStart',
      'listSessions',
      'listing',
      'noExisting',
      'listFailed',
      // The tool card shows no Done; questions are sent with Send answers.
      'toolDone',
      'submit',
    ]) {
      expect(Object.hasOwn(texts, key), key).toBe(false)
    }
  })

  it('thinking says what PRD-12 says', () => {
    expect(texts.thinking).toBe('Thinking')
    expect(texts.thinkingNow).toBe('Thinking…')
    expect(texts.thinkingNow.endsWith('…')).toBe(true)
    expect(texts.showThinking).toBe('Show thinking')
    expect(texts.hideThinking).toBe('Hide thinking')
  })

  it('context usage says what PRD-12 says', () => {
    expect(texts.contextPercent(23)).toBe('23%')
    expect(texts.contextTokens('46k', '200k')).toBe('46k / 200k tokens')
  })

  it('find says what PRD-11 says', () => {
    expect(texts.find).toBe('Find')
    expect(texts.noResults).toBe('No results')
    expect(texts.previousMatch).toBe('Previous match')
    expect(texts.nextMatch).toBe('Next match')
    expect(texts.closeSearch).toBe('Close search')
    expect(texts.matchCount(2, 3)).toBe('2/3')
  })

  it('PRD-10 texts', () => {
    const plain = {
      pinned: 'Pinned',
      pin: 'Pin',
      unpin: 'Unpin',
      folderNotFound: 'Folder not found',
      cantReadGit: "Can't read git",
      notOnAnyBranch: 'Not on any branch',
      groupBy: 'Group by',
      sortBy: 'Sort by',
      viewOptions: 'View options',
    }
    for (const [key, value] of Object.entries(plain)) {
      expect(texts[key as keyof typeof texts], key).toBe(value)
    }
    expect(texts.groupByName).toEqual({ project: 'Project', status: 'Status' })
    expect(texts.sortByName).toEqual({ added: 'Added', lastSent: 'Last sent' })
    expect(texts.cantReadGitWhy('x')).toBe("Can't read git: x")
    expect(texts.detachedAt('abc1234')).toBe('detached @ abc1234')
    expect(texts.statusMark.failed).toBe('Failed')
    expect(texts.statusMark.done).toBe('Done')
  })

  it('usage says what PRD-17 says', () => {
    expect(texts.usagePanel).toBe('Usage')
    expect(texts.usageNotSignedIn).toBe('Not signed in')
    expect(texts.usageUnavailable).toBe('Unavailable')
    expect(texts.usageStale).toBe('updates when this account runs again')
    expect(texts.usagePercent(86)).toBe('86%')
    expect(texts.usageNoReset).toBe('—')
    expect(texts.usageSoon).toBe('<1m')
    expect(texts.usageMinutes(52)).toBe('52m')
    expect(texts.usageHours(1, 52)).toBe('1h 52m')
    expect(texts.usageDays(4, 20)).toBe('4d 20h')
    expect(texts.usageUpdated('12/16 09:02')).toBe('Updated 12/16 09:02')
    expect(texts.usageTip(['86%', '4d 20h', '12/16 09:02'])).toBe('86% · 4d 20h · 12/16 09:02')
  })
})
