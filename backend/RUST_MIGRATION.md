# Backend Rust migration

## Scope

The Rust migration is complete. The former Python implementation is preserved in the Git archive branch `codex/archive-python-maintain-3.1.18`; the working tree contains only the Rust backend and its tests. Frontend files and unrelated repository directories remain in scope for the application.

## Path and naming policy

For each Python source file, the Rust counterpart is placed beside it under the same directory and keeps the same basename; only the language extension changes from `.py` to `.rs`. This is the closest possible match because a Rust source file cannot also have the Python `.py` extension.

Examples:

- `backend/src/module/network/request_url.py` → `backend/src/module/network/request_url.rs`
- `backend/src/test/test_title_parser.py` → `backend/src/test/test_title_parser.rs`

A new `backend/Cargo.toml` is required because the original project uses Python packaging metadata. Rust module roots and `mod` declarations are new Rust-only files; their necessity and exact paths will be recorded here as they are added.

## Runtime data and build assets

The Python build metadata, dependency files, development scripts, and container entrypoint have been removed from the working tree. JSON configuration and runtime data remain because the Rust implementation consumes them directly. The frontend build output remains generated and ignored by Git.

## Migration status

- Python inventory: 117 files.
- Rust counterparts originally created and reviewed: 117 mappings. The current
  source tree is the authoritative module list; removed compatibility modules
  remain documented only in the historical mapping below.
- Rust-only crate/test wiring added: `backend/Cargo.toml`, `backend/src/lib.rs`,
  `backend/src/module/mod.rs`,
  `backend/src/module/conf/mod.rs`, `backend/src/module/downloader/mod.rs`,
  `backend/src/module/network/mod.rs`, `backend/src/module/network/site/mod.rs`,
  `backend/src/module/utils/mod.rs`, `backend/src/module/models/mod.rs`,
  `backend/src/module/security/mod.rs`,
  `backend/src/module/downloader/client/mod.rs`,
  `backend/src/module/integration/mod.rs`,
  `backend/src/module/parser/mod.rs`, `backend/src/module/parser/analyser/mod.rs`,
  `backend/src/module/notification/mod.rs`,
  `backend/src/module/notification/plugin/mod.rs`,
  `backend/src/module/checker/mod.rs`, `backend/src/module/rss/mod.rs`,
  `backend/src/module/database/mod.rs`, `backend/src/module/api/mod.rs`,
  `backend/src/test/mod.rs`, `backend/src/module/__version__.rs`,
  `backend/src/module/network/__init__.rs`, and `backend/src/runtime.rs`,
  and `backend/src/test/test_request_url.rs`.
- Standalone staging prototype: `rust-rewrite/request_url/` (already checked with `cargo check`, `cargo test`, and Clippy).
- The staging prototype remains as a reference; the reviewed implementation is now
  mirrored under `backend/src/`.
- The models package uses `models/__init__.rs` as the canonical Rust module root
  through an explicit path declaration in `models/mod.rs`, preserving the Python
  package initializer's public exports while keeping the original basename.
- SQLModel/SQLAlchemy table metadata remains documented as constants/comments in
  the Rust model files. The database layer uses direct SQLite repositories and
  concrete facades for user, bangumi, RSS, torrent, and downloaded-episode data.
  The production runtime opens all five repositories against the configured
  SQLite database.
- RequestUrl preserves the Python form-post behavior by converting JSON
  objects into explicit form fields; multipart uploads use the existing
  `MultipartFile` type because Rust cannot safely infer Python's dynamic
  `files` mapping.
- The security package uses `jsonwebtoken`, `bcrypt`, `base64`, and `rand`;
  FastAPI dependency injection and the Python database session are represented
  by explicit Rust functions, locks, and repository traits. JWT verification,
  active-user checks, local-client bypasses, and password hashing are covered
  by deterministic unit tests.
- The standalone search-provider and OpenAI compatibility packages were
  removed from the runtime after their user-facing features were retired.
- The runtime owns its small worker stop signal directly; the former core
  compatibility package was removed after its other callers disappeared. The
  downloader package uses the qBittorrent client, retry behavior, content
  fetching, path policies, and program lifecycle operations are all testable
  without live external services. The Rust crate enables `tokio` for
  asynchronous lifecycle methods and reqwest `cookies/query` features for the
  qBittorrent client.
- The integration package preserves the ANI-RSS/TMDB cache flow with explicit
  repository, metadata-source, clock, and HTTP traits. Cache TTLs, temporary
  file replacement, retry boundaries, title normalization, downloaded-episode
  overlays, and concurrency limits are covered by injected unit-test doubles.
- The parser package keeps pure title/raw/torrent parsing local and makes
  Mikan, TMDB, image-cache, and HTTP calls explicit through traits.
  `title_parser.rs` was generated from the latest user-modified Python source;
  the original Python file remains untouched.
- The notification package preserves the Python router (Telegram, ServerChan,
  Bark, and WeCom). HTTP transport, poster loading, and poster lookup are
  explicit traits; non-200 responses and the Python `None`/false return
  conventions are tested without external services.
- The checker package contains the first-run configuration comparison used by
  the runtime; obsolete status/version probes and authentication adapters were
  removed after their production callers disappeared.
- The RSS package preserves source filtering, link parsing, ID generation,
  downloaded-episode upserts, and retry behavior through repository, source,
  parser, and downloader traits. The Rust implementation keeps the Python
  module basenames and uses `checker/mod.rs` and `rss/mod.rs` only as Rust
  module wiring.
- The obsolete update/migration package was removed after its startup callers
  disappeared. Startup now performs only the required poster-cache setup and
  direct runtime initialization; SQLite repositories keep the table names
  required to open existing AutoBangumi databases. The user repository creates
  the default `admin` account on first start.
- The database package uses direct SQLite repositories and concrete facades;
  the former generic in-memory repositories, `combine.rs`, and legacy user
  migration hooks are removed from the runtime.
- The Rust binary now has a real Tokio/Axum HTTP entry point in
  `backend/src/main.rs`. It loads migrated settings, initializes the log file,
  honors `AB_WEBUI_PORT` for local smoke runs, binds the configured host and
  port, installs graceful shutdown handling, serves the development root
  redirect, and exposes the migrated API router inventory. Poster/static-file
  behavior and the Python CORS contract are represented in the HTTP layer.
- `backend/src/runtime.rs` now connects the SQLite repositories, bcrypt
  authentication, JWT cookies/bearer tokens, settings persistence, and log
  storage to the HTTP layer. Login, refresh, logout, user update, config get/
  update, log get/clear, RSS refresh/torrent actions, RSS analysis,
  collection/subscription, poster refresh, local downloader
  episode scanning, ANI-RSS integration, and program start/stop/restart are
  wired to the Rust runtime. Synchronous downloader/parser/notification work
  is isolated in blocking tasks when called from Axum handlers. Unknown API
  paths return ordinary HTTP 404.
- Validation performed after wiring the runtime: `cargo fmt --all --check`,
  `cargo check --offline`, `cargo clippy --offline --all-targets -- -D
  warnings`, `cargo test --offline --all-targets` (342 library tests and 272
  binary tests passed), `git diff --check`, and runtime smoke checks using
  temporary SQLite databases for successful login, bearer
  authentication, RSS add/duplicate handling, RSS/torrent queries, program
  status, local/poster error responses, downloader status, ANI-RSS
  empty-cache response, and unknown-route 404 behavior.
- The Python-to-Rust mapping below is retained as migration history; the Python source files themselves are no longer part of the working tree.

## Python-to-Rust map

- `backend/src/main.py` → `backend/src/main.rs`
- `backend/src/module/__init__.py` → `backend/src/module/__init__.rs`
- `backend/src/module/__version__.py` → `backend/src/module/__version__.rs`
- `backend/src/module/ab_decorator/__init__.py` → `backend/src/module/ab_decorator/__init__.rs`
- `backend/src/module/ab_decorator/timeout.py` → `backend/src/module/ab_decorator/timeout.rs`
- `backend/src/module/api/__init__.py` → `backend/src/module/api/__init__.rs`
- `backend/src/module/api/auth.py` → `backend/src/module/api/auth.rs`
- `backend/src/module/api/bangumi.py` → `backend/src/module/api/bangumi.rs`
- `backend/src/module/api/config.py` → `backend/src/module/api/config.rs`
- `backend/src/module/api/integration.py` → `backend/src/module/api/integration.rs`
- `backend/src/module/api/log.py` → `backend/src/module/api/log.rs`
- `backend/src/module/api/program.py` → `backend/src/module/api/program.rs`
- `backend/src/module/api/response.py` → `backend/src/module/api/response.rs`
- `backend/src/module/api/rss.py` → `backend/src/module/api/rss.rs`
- `backend/src/module/api/search.py` → `backend/src/module/api/search.rs`
- `backend/src/module/checker/__init__.py` → `backend/src/module/checker/__init__.rs`
- `backend/src/module/checker/checker.py` → `backend/src/module/checker/checker.rs`
- `backend/src/module/conf/__init__.py` → `backend/src/module/conf/__init__.rs`
- `backend/src/module/conf/config.py` → `backend/src/module/conf/config.rs`
- `backend/src/module/conf/const.py` → `backend/src/module/conf/const.rs`
- `backend/src/module/conf/log.py` → `backend/src/module/conf/log.rs`
- `backend/src/module/conf/search_provider.py` → `backend/src/module/conf/search_provider.rs`
- `backend/src/module/core/__init__.py` → `backend/src/module/core/__init__.rs`
- `backend/src/module/core/program.py` → `backend/src/module/core/program.rs`
- `backend/src/module/core/status.py` → `backend/src/module/core/status.rs`
- `backend/src/module/core/sub_thread.py` → `backend/src/module/core/sub_thread.rs`
- `backend/src/module/database/__init__.py` → `backend/src/module/database/__init__.rs`
- `backend/src/module/database/bangumi.py` → `backend/src/module/database/bangumi.rs`
- `backend/src/module/database/combine.py` → `backend/src/module/database/combine.rs`
- `backend/src/module/database/downloaded_episode.py` → `backend/src/module/database/downloaded_episode.rs`
- `backend/src/module/database/engine.py` → `backend/src/module/database/engine.rs`
- `backend/src/module/database/rss.py` → `backend/src/module/database/rss.rs`
- `backend/src/module/database/torrent.py` → `backend/src/module/database/torrent.rs`
- `backend/src/module/database/user.py` → `backend/src/module/database/user.rs`
- `backend/src/module/downloader/__init__.py` → `backend/src/module/downloader/__init__.rs`
- `backend/src/module/downloader/client/__init__.py` → `backend/src/module/downloader/client/__init__.rs`
- `backend/src/module/downloader/client/aria2_downloader.py` → `backend/src/module/downloader/client/aria2_downloader.rs`
- `backend/src/module/downloader/client/qb_downloader.py` → `backend/src/module/downloader/client/qb_downloader.rs`
- `backend/src/module/downloader/client/tr_downloader.py` → `backend/src/module/downloader/client/tr_downloader.rs`
- `backend/src/module/downloader/download_client.py` → `backend/src/module/downloader/download_client.rs`
- `backend/src/module/downloader/exceptions.py` → `backend/src/module/downloader/exceptions.rs`
- `backend/src/module/downloader/path.py` → `backend/src/module/downloader/path.rs`
- `backend/src/module/integration/__init__.py` → `backend/src/module/integration/__init__.rs`
- `backend/src/module/integration/ani_rss.py` → `backend/src/module/integration/ani_rss.rs`
- `backend/src/module/manager/__init__.py` → `backend/src/module/manager/__init__.rs`
- `backend/src/module/manager/collector.py` → `backend/src/module/manager/collector.rs`
- `backend/src/module/manager/renamer.py` → `backend/src/module/manager/renamer.rs`
- `backend/src/module/manager/torrent.py` → `backend/src/module/manager/torrent.rs`
- `backend/src/module/models/__init__.py` → `backend/src/module/models/__init__.rs`
- `backend/src/module/models/api.py` → `backend/src/module/models/api.rs`
- `backend/src/module/models/bangumi.py` → `backend/src/module/models/bangumi.rs`
- `backend/src/module/models/config.py` → `backend/src/module/models/config.rs`
- `backend/src/module/models/response.py` → `backend/src/module/models/response.rs`
- `backend/src/module/models/rss.py` → `backend/src/module/models/rss.rs`
- `backend/src/module/models/torrent.py` → `backend/src/module/models/torrent.rs`
- `backend/src/module/models/user.py` → `backend/src/module/models/user.rs`
- `backend/src/module/network/__init__.py` → `backend/src/module/network/__init__.rs`
- `backend/src/module/network/request_contents.py` → `backend/src/module/network/request_contents.rs`
- `backend/src/module/network/request_url.py` → `backend/src/module/network/request_url.rs`
- `backend/src/module/network/site/__init__.py` → `backend/src/module/network/site/__init__.rs`
- `backend/src/module/network/site/mikan.py` → `backend/src/module/network/site/mikan.rs`
- `backend/src/module/notification/__init__.py` → `backend/src/module/notification/__init__.rs`
- `backend/src/module/notification/notification.py` → `backend/src/module/notification/notification.rs`
- `backend/src/module/notification/plugin/__init__.py` → `backend/src/module/notification/plugin/__init__.rs`
- `backend/src/module/notification/plugin/bark.py` → `backend/src/module/notification/plugin/bark.rs`
- `backend/src/module/notification/plugin/server_chan.py` → `backend/src/module/notification/plugin/server_chan.rs`
- `backend/src/module/notification/plugin/slack.py` → `backend/src/module/notification/plugin/slack.rs`
- `backend/src/module/notification/plugin/telegram.py` → `backend/src/module/notification/plugin/telegram.rs`
- `backend/src/module/notification/plugin/wecom.py` → `backend/src/module/notification/plugin/wecom.rs`
- `backend/src/module/parser/__init__.py` → `backend/src/module/parser/__init__.rs`
- `backend/src/module/parser/analyser/__init__.py` → `backend/src/module/parser/analyser/__init__.rs`
- `backend/src/module/parser/analyser/bgm_parser.py` → `backend/src/module/parser/analyser/bgm_parser.rs`
- `backend/src/module/parser/analyser/mikan_parser.py` → `backend/src/module/parser/analyser/mikan_parser.rs`
- `backend/src/module/parser/analyser/openai.py` → `backend/src/module/parser/analyser/openai.rs`
- `backend/src/module/parser/analyser/raw_parser.py` → `backend/src/module/parser/analyser/raw_parser.rs`
- `backend/src/module/parser/analyser/tmdb_parser.py` → `backend/src/module/parser/analyser/tmdb_parser.rs`
- `backend/src/module/parser/analyser/torrent_parser.py` → `backend/src/module/parser/analyser/torrent_parser.rs`
- `backend/src/module/parser/title_parser.py` → `backend/src/module/parser/title_parser.rs`
- `backend/src/module/rss/__init__.py` → `backend/src/module/rss/__init__.rs`
- `backend/src/module/rss/analyser.py` → `backend/src/module/rss/analyser.rs`
- `backend/src/module/rss/engine.py` → `backend/src/module/rss/engine.rs`
- `backend/src/module/searcher/__init__.py` → `backend/src/module/searcher/__init__.rs`
- `backend/src/module/searcher/provider.py` → `backend/src/module/searcher/provider.rs`
- `backend/src/module/searcher/searcher.py` → `backend/src/module/searcher/searcher.rs`
- `backend/src/module/security/__init__.py` → `backend/src/module/security/__init__.rs`
- `backend/src/module/security/api.py` → `backend/src/module/security/api.rs`
- `backend/src/module/security/jwt.py` → `backend/src/module/security/jwt.rs`
- `backend/src/module/update/__init__.py` → `backend/src/module/update/__init__.rs`
- `backend/src/module/update/cross_version.py` → `backend/src/module/update/cross_version.rs`
- `backend/src/module/update/data_migration.py` → `backend/src/module/update/data_migration.rs`
- `backend/src/module/update/version_check.py` → `backend/src/module/update/version_check.rs`
- `backend/src/module/utils/__init__.py` → `backend/src/module/utils/__init__.rs`
- `backend/src/module/utils/cache_image.py` → `backend/src/module/utils/cache_image.rs`
- `backend/src/test/__init__.py` → `backend/src/test/__init__.rs`
- `backend/src/test/test_ani_rss_cache.py` → `backend/src/test/test_ani_rss_cache.rs`
- `backend/src/test/test_bark.py` → `backend/src/test/test_bark.rs`
- `backend/src/test/test_database.py` → `backend/src/test/test_database.rs`
- `backend/src/test/test_database_migration.py` → `backend/src/test/test_database_migration.rs`
- `backend/src/test/test_lan_auth.py` → `backend/src/test/test_lan_auth.rs`
- `backend/src/test/test_local_episodes.py` → `backend/src/test/test_local_episodes.rs`
- `backend/src/test/test_multilingual_title_match.py` → `backend/src/test/test_multilingual_title_match.rs`
- `backend/src/test/test_openai.py` → `backend/src/test/test_openai.rs`
- `backend/src/test/test_path_parser.py` → `backend/src/test/test_path_parser.rs`
- `backend/src/test/test_qb_api_key.py` → `backend/src/test/test_qb_api_key.rs`
- `backend/src/test/test_raw_parser.py` → `backend/src/test/test_raw_parser.rs`
- `backend/src/test/test_rss_engine.py` → `backend/src/test/test_rss_engine.rs`
- `backend/src/test/test_title_parser.py` → `backend/src/test/test_title_parser.rs`
- `backend/src/test/test_tmdb.py` → `backend/src/test/test_tmdb.rs`
- `backend/src/test/test_tmdb_candidate.py` → `backend/src/test/test_tmdb_candidate.rs`
- `backend/src/test/test_torrent_download_failure.py` → `backend/src/test/test_torrent_download_failure.rs`
- `backend/src/test/test_torrent_parser.py` → `backend/src/test/test_torrent_parser.rs`

The Python source files listed in this historical mapping were archived before
removal. Their Rust counterparts are now the only executable backend sources.
