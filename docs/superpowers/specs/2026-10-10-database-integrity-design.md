# Database Integrity and Deletion Consistency Design

## Goal

消除 RSS/番组删除时的 SQLite 外键错误，阻止新的孤儿引用，并在启动时修复现有的无效关联；同时避免下载器删除失败后本地规则已经被删除。

## Scope and constraints

- 保留种子历史记录；删除 RSS 或番组时只清空可选的外键，不删除 `torrent` 历史行。
- `downloadedepisode` 没有可保留的无主语义；发现无效番组引用时删除该无效记录。
- 不修改通知海报匹配启发式或通知 provider 行为。
- 不重置、不回退工作区已有的 Rust 迁移改动。
- SQLite 外键在所有应用连接上启用；新旧数据库都使用相同的约束结构。
- 数据库内跨表删除必须在一个 SQLite 事务中完成。

## Design

`SqliteConnection` 在创建连接时执行 `PRAGMA foreign_keys = ON`。`AppDatabase::open` 在仓储表完成兼容迁移后执行一次幂等的关系完整性迁移：为没有外键的旧 `torrent`/`downloadedepisode` 表重建带约束的表，保留原表的全部非隐藏列、显式索引和触发器，先解除或清理无效引用，再恢复索引；当前已有的 194 条无主 `torrent.bangumi_id` 会被置空。`downloadedepisode.bangumi_id` 同时建立关系索引以支撑单番组删除与下载记录查询。

`AppDatabase` 提供单番组和全量重置的事务操作。事务先清空 `torrent.bangumi_id`，再删除下载记录和番组规则。RSS 删除继续使用现有的“解除 `rss_id` + 删除 RSS”事务。`AppRuntime::from_repository` 作为测试/兼容回退路径，也必须先解除对应 torrent 外键。

带 `file=true` 的番组删除先调用下载器删除；下载器失败时数据库保持不变。下载器成功后再提交数据库删除。跨下载器和 SQLite 无法构成真正的分布式事务，因此将数据库操作放在下载器成功之后，优先避免“规则已删但种子仍在”的用户可见状态。

## Verification

- 单元测试覆盖外键开关、无外键旧表迁移、孤儿修复、番组单删/重置、RSS 单删、下载器失败不删规则。
- 使用真实文件 SQLite 数据库运行后端完整测试，并运行 `cargo fmt --check`、`git diff --check`。
- 构建并校验 macOS `.app` 的后端/WebUI 嵌入内容和代码签名。
