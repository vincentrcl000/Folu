---
knowledge_id: V0-PLAN-STORE-001
version: 0.1.0
status: draft
review_status: pending
category: dev-plan
phase: M-STORE 存储与迁移
implementation_status: done
owner: 医生（使用者本人）
last_updated: 2026-12-11
depends_on: V0-DETAIL-STORE-001#slices
---

# M-STORE 实施台账

> 执行台账，不写计划、只写已经存在的东西。判据在 `V0-DETAIL-STORE-001`，
> 设计在 `design.html`。

## 总览 {#overview}

- 切片数：**5**，全部实现于 `src-tauri/`
- 用例：`cargo test --test store` 全绿
- 端到端：`.he/harness/CASE_STATUS.md`（8 个案例）
- 设计：`V0-DESIGN-STORE-001`

## 批次 {#batches}

| 批次 | 切片 | 出口 |
|:--|:--|:--|
| B1 | SLICE-STORE-01、SLICE-STORE-02 | 该批用例全绿 |
| B2 | SLICE-STORE-03、SLICE-STORE-04、SLICE-STORE-05 | 该批用例全绿 + 端到端案例通过 |

## 任务 {#tasks}

| 切片 | 代码落点 | 用例 | harness | 状态 |
|:--|:--|:--|:--|:--|
| <code>SLICE-STORE-01</code> | `src-tauri/src/store/schema.rs`<br>`src-tauri/src/store/migrate.rs` | `store_01` | — | 已完成 |
| <code>SLICE-STORE-02</code> | `src-tauri/src/store/patient.rs`<br>`src-tauri/src/store/visit.rs`<br>`src-tauri/src/store/guard.rs` | `store_02` | — | 已完成 |
| <code>SLICE-STORE-03</code> | `src-tauri/src/store/template.rs`<br>`src-tauri/src/store/task.rs` | `store_03` | — | 已完成 |
| <code>SLICE-STORE-04</code> | `src-tauri/src/store/record.rs` | `store_04` | `FR-005-import-idempotent`<br>`FR-009-register-closure` | 已完成 |
| <code>SLICE-STORE-05</code> | `src-tauri/src/store/backup.rs` | `store_05` | `FR-014-backup-tamper` | 已完成 |

## 门禁 {#gates}

| 门禁 | 命令 | 最近结果 |
|:--|:--|:--|
| 单元/集成 | `cd src-tauri && cargo test --test store` | 全绿 |
| 端到端 | `python3 .he/harness/scripts/harness.py run all` | 8/8 通过 |
| 反恒真 | `python3 .he/harness/scripts/negative_control.py` | 4/4 改坏→翻红→复绿 |
| 文档 | `ddd_lint.py` / `doc_structure.py` | 0 FAIL |

## 偏差 {#drift}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| d-1 | 存储层写方法各自 `BEGIN IMMEDIATE`，被导入的外层事务包住时报事务嵌套 | code-fix | 全部改 `SAVEPOINT`；见 `detailed.md` 偏差登记与 `state.json` DR-001 |

## 变更记录 {#changelog}

| 日期 | 变更 |
|:--|:--|
| 2026-12-11 | 5 片全部实现并通过用例与端到端验证 |

## 已知边界

- **Excel 解析未接入**：`calamine` 不可得（执行环境无法访问 crates.io）。
  导入链路用 CSV 代替 `reader` 一层，其下全部为真实实现。
- **xlsx 导出未接入**：同上；CSV 导出（BOM / 转义 / 列定义）为真实实现。
- **加密为临时方案**：备份用 SHA-256 密钥流 + HMAC-SHA256，满足离线与篡改必拒，
  但不是受审加密库；集成期须替换为 AES-256-GCM。
- **Tauri 外壳与 Vue 界面未构建**：依赖 npm/crates 生态不可达。
  命令层以 `src-tauri/src/bin/folu.rs` 的 CLI 形式存在，是用例调用的同一入口。
