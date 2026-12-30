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

審查者判斷一個新增或改寫的測試該放哪一層時看這一節。下表是 alweice-hub 每一層的測試用什麼工具、放在哪、適合驗什麼；規則列在表後。

| 層 | 工具 | 放在哪 | 適合驗什麼 |
| :--- | :--- | :--- | :--- |
| Rust 單元 | `cargo nextest`（`cargo xtask ci` 跑） | 模組旁的 `tests.rs`（模組裡 `#[cfg(test)] mod tests;` 指過去） | 單一函式、型別、狀態機的規則 |
| Rust 的 API／整合 | `cargo nextest`（`cargo xtask ci` 跑；要 test hooks 的帶 `--features hub-cli/test-hooks`） | `crates/<crate>/tests/` | `crates/hub-core/tests/`：`tests/common/mod.rs` 的 `TestCore` 在同一個 process 裡起 core，用 raw HTTP 打 API、收事件 socket；驗 HTTP 端點的狀態碼、body、header、request 檢查、登入、事件的內容與順序，以及 session script（`TestCore` 的 `session_script`，檔案開頭 `#![cfg(feature = "test-hooks")]`）驅動的 agent 行為，不碰真的 CLI。`crates/hub-cli/tests/`：跑建好的 `alweice-hub` 執行檔（`tests/common/mod.rs`；要建出執行檔、開另一個 process，比 `TestCore` 高一層），只驗整個 CLI 執行檔才看得到的——CLI 的輸出與 exit code、子命令之間怎麼接；單看 core 的 API 或單一函式的，放較低的一層。會動真的 OS 設定的：`#[ignore]`，`HUB_TEST_REAL_OS=1` 才做事（`crates/hub-cli/tests/real_os.rs`、`crates/hub-platform/tests/real_os.rs` 檔頭）；CI 用 `cargo xtask real-os` 跑 |
| web 元件 | vitest（jsdom、`@vue/test-utils`） | `web/tests/*.test.ts`；`web/tests/harness.ts` 的假 `fetch`／`WebSocket`（`useFakeCore()`） | 畫面的狀態、文字、互動；web 對 API 的呼叫（方法、路徑、body），以及它對回應和事件的反應 |
| e2e | Playwright；`cargo xtask e2e`（`xtask/src/e2e.rs`：建好執行檔、啟動真的 core、真的 Chromium） | `web/e2e/*.spec.ts` | **只有**真的瀏覽器加真的 core 一起才看得到的行為：web 與 core 整條來回接在一起是否成立（例：登入 cookie 在重新整理與重開瀏覽器後還在、兩個視窗之間的同步、core 推的事件出現在畫面上），以及瀏覽器本身才有的行為（字型的實際算繪、捲動、焦點） |

| 類別 | 什麼情況算 | 嚴重度 |
| :--- | :--- | :--- |
| 測試層級 | 新增或改寫的端到端測試（`web/e2e/` 的 Playwright，或 `crates/hub-cli/tests/` 這類跑整個執行檔的）驗的東西，在上表較低的一層就觀察得到。finding 寫出是哪一層、放哪個資料夾。「較低的一層」：對 `web/e2e/` 的 e2e，指 Rust 單元、`crates/hub-core/tests/` 的 API 整合、`web/tests/` 的 web 元件；對 `crates/hub-cli/tests/` 這類跑整個執行檔的測試，指不用建出執行檔、不開另一個 process 就觀察得到的層：Rust 單元，以及 `crates/hub-core/tests/` 的 `TestCore`（同一個 process 裡的 API 整合）。例：只看 API 的回應或事件的 e2e → `crates/hub-core/tests/` 的 `TestCore`；只看畫面的狀態、文字或 web 呼叫了哪個 API 的 e2e → `web/tests/` 的 vitest；`crates/hub-cli/tests/` 裡跑執行檔、只為了看 core 的某個 HTTP 端點回什麼的測試 → `crates/hub-core/tests/` 的 `TestCore`；只為了看一個函式怎麼算出設定值的 → 那個模組旁 `tests.rs` 的 Rust 單元測試。這一列取代 dev-team:review 預設的同名一列 | WARN |
