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
      listConversations: 'List conversations',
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
      nextNeedsYou: 'Next one that needs you',
      noMatching: 'No matching conversations',
      resetFilters: 'Reset filters',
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
  })

  it('keeps every older text as it was', () => {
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
      agentsTitle: 'Agents',
      reconnecting: 'Reconnecting…',
      detectedClis: 'Detected CLIs',
      unknownVersion: 'unknown version',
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
      sessions: 'Sessions',
      closeTab: 'Close tab',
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
      send: 'Send',
      stop: 'Stop',
      stopping: 'Stopping…',
      queued: 'Queued',
      notSent: 'Not sent',
      cancelled: 'Cancelled',
      submit: 'Submit',
      modelLabel: 'Model',
      modeLabel: 'Mode',
      end: 'End',
      resume: 'Resume',
      resuming: 'Resuming…',
      interrupted: 'Interrupted.',
      waiting: 'Waiting',
      newSession: 'New session',
      firstMessage: 'First message',
      start: 'Start',
      starting: 'Starting…',
      noAvailableAgents: 'No available agents.',
      fieldAgent: 'Agent',
      fieldWorkingFolder: 'Working folder',
      workingFolderPlaceholder: 'Absolute path',
      listSessions: 'List sessions',
      listing: 'Listing…',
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
    expect(texts.removeConfirm('work', '/c')).toBe(
      'Remove "work"? This only removes it from Alweice Hub; files in /c are not touched.',
    )
    expect(texts.removeAgentSessions(2)).toBe('Its 2 session(s) will also be removed from the list.')
    expect(texts.removeAgentRunning(1)).toBe('1 of them are running and will be ended.')
    expect(texts.couldntStop('x')).toBe("Couldn't stop: x")
    expect(texts.couldntSwitch('x')).toBe("Couldn't switch: x")
    expect(texts.couldntResume('x')).toBe("Couldn't resume: x")
    expect(texts.exited('work', 'x')).toBe('work exited: x')
    expect(texts.turnError('x')).toBe('This turn failed: x')
    expect(texts.removeLiveSessionConfirm('T', 'work')).toBe(
      'End and remove "T" from Alweice Hub? The agent will be stopped. The conversation stays in work\'s own history; you can add it back later.',
    )
    expect(texts.removeSessionConfirm('T', 'work')).toBe(
      'Remove "T" from Alweice Hub? The conversation stays in work\'s own history; you can add it back later.',
    )
    expect(texts.couldntStart('x')).toBe("Couldn't start: x")
    expect(texts.noExisting('work', '/w')).toBe('No sessions found for work in /w.')
    expect(texts.listFailed('work', 'x')).toBe("Couldn't list sessions for work: x")
  })
})
