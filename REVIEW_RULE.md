# alweice-hub 的 review 規則

疊在 dev-team:review 的預設規則上：預設規則每次都套用，這份只寫 alweice-hub 自己的。符合一條就是一個 finding。**嚴重度是上限**：實際落在哪裡由 `reviewer.md`〈範圍與嚴重度〉決定，證據不夠就往下降。沒寫嚴重度的是 NOTE。

## Claude Code SDK 對照

diff 動到 `crates/hub-agent-claude/src/` 時，取最新版官方 Claude Agent SDK 的原始碼（`uv run --no-project --refresh-package claude-agent-sdk --with claude-agent-sdk python -I -c "import claude_agent_sdk, os; print(os.path.dirname(claude_agent_sdk.__file__))"` 印出的資料夾）對照。這一節的嚴重度上限是 BUG。

| 類別 | 什麼情況算 | 嚴重度 |
| :--- | :--- | :--- |
| SDK：沒標出處 | 移植的函式沒有標出 SDK 的檔案、函式名稱、移植時的版本 | WARN |
| SDK：行為不同 | 行為跟最新版 SDK 的對應函式不同，而且那段沒有註解寫明理由 | BUG |
| SDK：沒跟進 | 最新版 SDK 的對應函式比註解記的版本有改動，而 diff 沒有跟進（附 SDK 的改動摘要）。同一處已經算進「行為」那條（SDK：行為不同）的，不再另開 | WARN |
| SDK：自己發明 | SDK 對同一件事已經有做法，diff 卻改用自己發明、協定上沒有的做法（例如自己發明控制請求的欄位）。同一處已經算進這條的，不再另開「SDK：行為不同」 | BUG |

## 註解

`AGENTS.md` 規則 5：不寫註解，只有那裡列的例外可以留。

| 類別 | 什麼情況算 | 嚴重度 |
| :--- | :--- | :--- |
| 註解：重述程式 | 新加或改寫的註解不屬於規則 5 的例外，包括說明自己的設計選擇、替寫法找理由、寫 PRD 或決策編號。finding 寫出該改名、拆函式、補測試，還是直接刪。這一列取代 dev-team:review 預設的同名一列 | BUG |

## 測試層級

審查者判斷一個新增的整合測試或 e2e 該不該有、該放哪一層時看這一節。三條標準：

1. 單元測試驗得出來的，就不寫整合測試。
2. 整合測試與 e2e 只驗嚴重的問題（下面的嚴重清單）。
3. 每個主要功能留一個「正常走完」的整合測試或 e2e，只走成功的情況。

**嚴重清單**（取代 dev-team:review 預設的清單）：

- 安全性：沒登入或鎖定時能用 API、讀到或寫到不該碰的路徑、裝了簽章或 `SHA256SUMS` 不對的更新、密鑰外流
- 資料遺失或損壞：檔案、對話、設定、`hub.db` 不見或壞掉（含搬移、複製、刪除、migration、自動存檔的衝突）
- Hub 起不來或回不去：安裝或更新失敗後沒有退回能用的舊版，本機與遠端都算
- agent 失控：按了停止還在跑、額度到了沒停、沒經同意就執行需要同意的動作

**哪些算單元、哪些算整合**：Rust 單元（`tests.rs`）與 web 元件（vitest、假的 `fetch`／`WebSocket`）算單元；`crates/<crate>/tests/`（含 `PartCore`、`TestCore`、跑執行檔的、連 sshd container 的）與 `web/e2e/` 算整合與 e2e。

下表是 alweice-hub 每一層的測試用什麼工具、放在哪、適合驗什麼；規則列在表後。整合之間選能驗到的最低一層：`crates/<part>/tests/` → `crates/hub-core/tests/` → `crates/hub-cli/tests/`、`web/e2e/`。

| 層 | 工具 | 放在哪 | 適合驗什麼 |
| :--- | :--- | :--- | :--- |
| Rust 單元 | `cargo nextest`（`cargo xtask ci` 跑） | 模組旁的 `tests.rs`（模組裡 `#[cfg(test)] mod tests;` 指過去） | 單一函式、型別、狀態機的規則，包括錯誤與邊界情況 |
| Rust 的 API／整合 | `cargo nextest`（`cargo xtask ci` 跑；要 test hooks 的帶 `--features hub-cli/test-hooks`） | `crates/<crate>/tests/` | 嚴重清單上、單元測試觀察不到的問題，以及主要功能正常走完的那一個。`crates/<part>/tests/`：`hub-base` 的 `PartCore` 只起一個部分，用 raw HTTP 打它的 API；驗一個部分（和它可以用的部分）就看得到的。`crates/hub-core/tests/`：`tests/common/mod.rs` 的 `TestCore` 在同一個 process 裡起整個 core，用 raw HTTP 打 API、收事件 socket，也可以用 session script（`TestCore` 的 `session_script`，檔案開頭 `#![cfg(feature = "test-hooks")]`）驅動 agent，不碰真的 CLI；驗要好幾個部分接起來才看得到的。`crates/hub-cli/tests/`：跑建好的 `alweice-hub` 執行檔（`tests/common/mod.rs`；要建出執行檔、開另一個 process，比 `TestCore` 高一層）；驗整個執行檔才看得到的，例如安裝或更新失敗後退回舊版。會動真的 OS 設定的：`#[ignore]`，`HUB_TEST_REAL_OS=1` 才做事（`crates/hub-cli/tests/real_os.rs`、`crates/hub-platform/tests/real_os.rs` 檔頭）；CI 用 `cargo xtask real-os` 跑 |
| web 元件 | vitest（jsdom、`@vue/test-utils`） | `web/tests/*.test.ts`；`web/tests/harness.ts` 的假 `fetch`／`WebSocket`（`useFakeCore()`） | 畫面的狀態、文字、互動；web 對 API 的呼叫（方法、路徑、body），以及它對回應和事件的反應 |
| e2e | Playwright；`cargo xtask e2e`（`xtask/src/e2e.rs`：建好執行檔、啟動真的 core、真的 Chromium） | `web/e2e/*.spec.ts` | 嚴重清單上、**只有**真的瀏覽器加真的 core 一起才看得到的問題（例：鎖定後畫面還能用 API、自動存檔的衝突蓋掉檔案），以及要從畫面一路走到 core 的主要功能正常走完的那一個 |

| 類別 | 什麼情況算 | 嚴重度 |
| :--- | :--- | :--- |
| 測試層級 | 新增的整合測試或 e2e 有下面任一種情況。**(1)** 不屬於「嚴重清單上的問題，而且單元測試觀察不到」，也不屬於「主要功能正常走完的那一個，而且這個功能還沒有這種測試」。**(2)** 放在比需要更高的一層：照上面的順序，較低的一層就驗得到。finding 寫出該改成哪一層的哪種測試，或直接拿掉。搬位置、改名、為了配合產品改動而改寫的舊測試不算新增。這一列取代 dev-team:review 預設的同名一列 | WARN |
