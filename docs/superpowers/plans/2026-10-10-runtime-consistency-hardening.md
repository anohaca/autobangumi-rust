# Runtime Consistency Hardening Implementation Plan

> **For agentic workers:** Follow this plan task-by-task. Keep the progress ledger updated after each task.

**Goal:** 修复除第 4 项（通知海报匹配启发式）以外的已审查问题，并让后端、前端和 `.app` 产物保持一致。

**Architecture:** 在现有 Rust `AppRuntime`/SQLite RSS repository 边界补上串行化、输入预校验和错误传播；在 Vue API hook 与 store 之间等待异步刷新；将 TMDB 元数据失败冷却统一应用到所有刷新入口。通知海报匹配代码不改动。

**Tech Stack:** Rust, Tokio/Axum, SQLite, Vue 3, TypeScript, Vite, macOS app bundle/signing.

**Spec:** 用户要求“除了 4 都修复”，并要求由本代理亲自完成测试验证。

---

## Global Constraints

- 不修改第 4 项：`backend/src/module/database/bangumi.rs` 中通知海报匹配启发式及通知 provider 行为保持不变。
- 保留当前工作区中已有的迁移和 API 合同改动，不做回退或无关重构。
- 批量操作先完成全部 ID 校验并去重，再执行副作用；无法跨 qBittorrent 文件删除建立真正事务时，至少保证坏 ID/重复 ID 不造成可避免的部分执行。
- SQLite 读错误必须在运行时路径上向上传递，不能继续伪装成“没有 RSS”。
- 先写回归测试并确认测试失败，再写实现；完成后运行后端、前端、差异检查和 `.app` 签名验证。

## Task 1: Serialize RSS mutations and harden RSS batches

**Files:** `backend/src/runtime/rss.rs`, `backend/src/runtime.rs`, related RSS handler tests.

- Make delete and batch RSS mutations acquire the same RSS refresh/mutation lock used by refresh, so a deletion cannot race an in-flight refresh snapshot/persist path.
- Normalize batch IDs in stable order and reject empty/missing IDs before any deletion or enable/disable side effect.
- Add tests for duplicate batch IDs and for deletion blocking behind the refresh lock.

## Task 2: Propagate RSS repository read failures

**Files:** `backend/src/module/database/rss.rs`, `backend/src/runtime/rss.rs`, `backend/src/runtime.rs`, affected repository tests/call sites.

- Change RSS repository read methods used by runtime (`by_id`, `active`, `aggregate`, and filtered reads as applicable) to return explicit errors.
- Propagate those errors through RSS validation, listing, and refresh aggregation instead of returning `None`/empty collections.
- Add or update tests so successful reads still behave identically and error paths remain typed/visible.

## Task 3: Make batch bangumi mutations prevalidated

**Files:** `backend/src/runtime/bangumi.rs`, `backend/src/server/handlers/bangumi.rs`, `backend/src/runtime.rs`.

- Add runtime-level batch helpers that deduplicate IDs, validate every target first, and only then execute deletion/disable side effects.
- Route HTTP batch handlers through those helpers.
- Add regression coverage for duplicate IDs and invalid IDs not causing partial mutation.

## Task 4: Await frontend refresh callbacks

**Files:** `webui/src/hooks/useApi.ts`, `webui/src/store/rss.ts`, `webui/src/store/bangumi.ts`, `webui/src/components/ab-add-rss.vue`.

- Allow `onSuccess` callbacks to be async and await them inside `useApi`.
- Await list refreshes before clearing selection or closing the add dialog, so UI state cannot report success while still showing stale data or hide refresh failures.
- Keep the existing notification behavior and API shapes intact.

## Task 5: Apply one TMDB failure cooldown to every refresh entry point

**Files:** `backend/src/runtime/rss.rs`, `backend/src/runtime.rs`.

- Remove the refresh-source-dependent bypass so manual and scheduled refreshes share the same metadata failure cooldown.
- Add deterministic unit tests for blocked retries during cooldown and allowed retries after cooldown.

## Task 6: Verify and rebuild

- Run Rust formatting check and all backend targets/tests.
- Run Vue typecheck and Vite production build.
- Run `git diff --check`.
- Rebuild `build/AutoBangumi.app`, verify embedded backend/frontend hashes, and run strict deep code-sign verification.
- Record results in `.superpowers/sdd/2026-10-10-runtime-consistency-hardening/progress.md`.

