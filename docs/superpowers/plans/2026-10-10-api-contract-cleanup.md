# API Contract Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (recommended) or superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove legacy HTTP interface behavior and make RSS batch operations report real failures instead of unconditional success.

**Architecture:** Keep the current Rust router and current WebUI API methods as the single contract. Add route-level regression tests proving legacy methods and paths are rejected, then tighten RSS runtime validation so batch operations fail on empty, missing, or storage-error inputs.

**Tech Stack:** Rust, Axum, Tokio, SQLite repositories, Vue/TypeScript WebUI, Cargo tests, vue-tsc, Vite.

**Spec:** User request: “修复,旧接口全删除只用新的”.

## Global Constraints

- Do not preserve legacy HTTP methods or legacy aliases.
- Do not revert unrelated existing migration, notification, packaging, or metadata changes.
- Tests and verification must be run by the main agent.
- The final packaged macOS app must contain the verified Rust backend and WebUI.

## Review Focus

- Legacy method on a current path must return method-not-allowed: route contract tests in `backend/src/server/router.rs`.
- Legacy program alias path must return not-found: route contract tests in `backend/src/server/router.rs`.
- Empty RSS batch input must return a business error: runtime test in `backend/src/runtime.rs`.
- Missing RSS IDs must not produce a success message: runtime test in `backend/src/runtime.rs`.
- Storage errors must propagate from RSS batch deletion: implementation maps repository errors to `RuntimeError::Storage`.

### Task 1: Remove legacy route behavior

**Files:**
- Modify: `backend/src/server/handlers/rss.rs`
- Modify: `backend/src/server/router.rs`
- Test: `backend/src/server/router.rs`

**Interfaces:**
- Produces the current-only route contract used by `webui/src/api/*.ts`.

- [ ] Write failing tests for legacy RSS methods and confirm current methods still match.
- [ ] Run the route tests and observe the expected failures against the retained POST compatibility route.
- [ ] Remove the legacy POST registration and obsolete compatibility test expectation.
- [ ] Add rejection coverage for legacy auth, log, Bangumi, RSS, and program methods/aliases.
- [ ] Run the route test group and confirm all current-only assertions pass.

### Task 2: Make RSS batch operations truthful

**Files:**
- Modify: `backend/src/runtime/rss.rs`
- Test: `backend/src/runtime.rs`

**Interfaces:**
- `AppRuntime::set_rss_enabled(ids, enabled)` and `AppRuntime::delete_rss_list(ids)` continue returning `RuntimeResult<RuntimeMessage>`.

- [ ] Write failing tests for empty batches and missing RSS IDs.
- [ ] Run them and confirm the current unconditional-success behavior fails the assertions.
- [ ] Reject empty batches, propagate repository errors, and return a business error when any requested ID is missing.
- [ ] Run the focused runtime tests and confirm they pass.

### Task 3: Full verification and packaging

**Files:**
- Modify: `build/AutoBangumi.app` generated package only.

- [ ] Run formatting, full backend tests, WebUI type checking, and production build.
- [ ] Build the release backend and refresh the packaged app resources.
- [ ] Verify the app signature and backend/WebUI hashes.
- [ ] Review the final diff for scope and report any pre-existing failures separately.
