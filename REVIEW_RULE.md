# alweice-hub 的 review 規則

疊在 dev-team:review 的預設規則上：預設規則每次都套用，這份只寫 alweice-hub 自己的。符合一條就是一個 finding。**嚴重度是上限**：實際落在哪裡由 `reviewer.md`〈範圍與嚴重度〉決定，證據不夠就往下降。沒寫嚴重度的是 NOTE。

## Claude Code SDK 對照

diff 動到 `crates/hub-agent/src/adapters/claude/` 時，取最新版官方 Claude Agent SDK 的原始碼（`uv run --no-project --refresh-package claude-agent-sdk --with claude-agent-sdk python -I -c "import claude_agent_sdk, os; print(os.path.dirname(claude_agent_sdk.__file__))"` 印出的資料夾）對照。這一節的嚴重度上限是 BUG。

| 類別 | 什麼情況算 | 嚴重度 |
| :--- | :--- | :--- |
| SDK：沒標出處 | 移植的函式沒有標出 SDK 的檔案、函式名稱、移植時的版本 | WARN |
| SDK：行為不同 | 行為跟最新版 SDK 的對應函式不同，而且那段沒有註解寫明理由 | BUG |
| SDK：沒跟進 | 最新版 SDK 的對應函式比註解記的版本有改動，而 diff 沒有跟進（附 SDK 的改動摘要）。同一處已經算進「行為」那條（SDK：行為不同）的，不再另開 | WARN |
| SDK：自己發明 | SDK 對同一件事已經有做法，diff 卻改用自己發明、協定上沒有的做法（例如自己發明控制請求的欄位）。同一處已經算進這條的，不再另開「SDK：行為不同」 | BUG |
