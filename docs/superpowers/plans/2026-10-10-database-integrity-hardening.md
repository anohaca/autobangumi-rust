# Database Integrity Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 修复 RSS/番组删除相关的外键错误、孤儿数据和下载器失败后的状态不一致，并重新验证 `.app` 产物。

**Architecture:** 由 `SqliteConnection` 统一开启 SQLite 外键；由 `AppDatabase` 负责旧表关系迁移、孤儿修复和跨表事务；运行时的兼容回退路径执行同样的解除引用；下载器文件操作成功后才提交番组数据库删除。通知海报匹配逻辑不触碰。

**Tech Stack:** Rust, rusqlite, SQLite, Tokio/Axum, macOS app packaging.

**Spec:** `docs/superpowers/specs/2026-10-10-database-integrity-design.md`

## Global Constraints

- 保留 `torrent` 历史行，只清空无效的 `bangumi_id`/`rss_id`。
- 无效 `downloadedepisode` 行删除。
- 所有应用 SQLite 连接启用 `PRAGMA foreign_keys = ON`。
- 跨表删除使用同一事务。
- 不修改通知海报匹配启发式和 provider 行为。
- 保留工作区既有迁移和 API 改动，不做 reset/checkout。

## Review Focus

- 已有无外键旧表升级时，索引和全部历史列必须保留。
- 启动修复必须能处理 torrent 同时存在无效 `bangumi_id` 和 `rss_id`。
- `downloadedepisode.bangumi_id` 是 NOT NULL，孤儿行必须清理而不能置空。
- 单删、重置和兼容回退路径必须使用相同的引用清理语义。
- 下载器失败时不能先删除本地番组规则。

---

### Task 1: Enable and migrate SQLite relationships

**Files:**
- Modify: `backend/src/module/database/connection.rs`
- Modify: `backend/src/module/database/app.rs`
- Modify: `backend/src/module/database/torrent.rs`
- Modify: `backend/src/module/database/downloaded_episode.rs`
- Test: `backend/src/module/database/connection.rs`, `backend/src/module/database/app.rs`

**Interfaces:**
- Produces: `AppDatabase::open` repairs invalid references and leaves `torrent` and `downloadedepisode` with the expected foreign keys.

- [x] Write tests for `PRAGMA foreign_keys = 1`, legacy table upgrade, and orphan repair.
- [x] Run the focused database tests and confirm they fail because connections are currently off and tables are missing foreign keys.
- [x] Enable foreign keys in `configure_connection`; add idempotent AppDatabase schema/repair transaction and table rebuild helpers that preserve legacy columns, indexes, and triggers.
- [x] Run the focused tests and confirm they pass, including index preservation and `PRAGMA foreign_key_check`.
- [x] Run `cargo fmt --check` and the focused test target.

### Task 2: Make bangumi deletion and reset relation-safe

**Files:**
- Modify: `backend/src/module/database/app.rs`
- Modify: `backend/src/module/database/torrent.rs`
- Modify: `backend/src/runtime/bangumi.rs`
- Test: `backend/src/module/database/app.rs`, `backend/src/runtime.rs`

**Interfaces:**
- Consumes: Task 1’s enforced `torrent.bangumi_id -> bangumi.id` relationship.
- Produces: coordinator and fallback delete/reset paths detach torrent references before deleting bangumi rows.

- [x] Add failing tests asserting torrent history remains with `bangumi_id = NULL` after single delete and reset.
- [x] Run those tests and confirm they fail against the current implementation.
- [x] Add coordinator detach statements, a torrent `detach_bangumi` helper, and use it in fallback paths.
- [x] Run focused tests and confirm they pass.

### Task 3: Preserve local rules when downloader deletion fails

**Files:**
- Modify: `backend/src/runtime/bangumi.rs`
- Test: `backend/src/runtime.rs`

**Interfaces:**
- Consumes: Task 2’s relation-safe database deletion.
- Produces: `delete_bangumi_with_file(..., true)` performs downloader deletion before local deletion.

- [x] Add a failing test using the existing unsupported downloader fixture; assert the bangumi and torrent rows still exist after the error.
- [x] Run it and confirm the current order fails the assertion.
- [x] Move downloader deletion before database deletion while preserving response semantics.
- [x] Run runtime tests and confirm the regression passes.

### Task 4: Full verification, repair the active database, and package

**Files:**
- Modify only if required by verification: files from Tasks 1–3.
- Artifact: `build/AutoBangumi.app`

- [x] Run the full backend test suite, frontend typecheck/build, format and diff checks.
- [x] Run a safe backup plus the idempotent orphan repair against the active database, then verify zero foreign-key violations.
- [x] Rebuild the macOS app and verify embedded backend/WebUI hashes and deep code signing.
- [x] Record the final test/build evidence in the ledger.
