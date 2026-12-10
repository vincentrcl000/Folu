---
knowledge_id: V0-PLAN-IMPORT-001
version: 0.1.0
status: draft
review_status: pending
category: dev-plan
phase: M-IMPORT 名单导入
implementation_status: done
owner: 医生（使用者本人）
last_updated: 2026-12-11
depends_on: V0-DETAIL-IMPORT-001#slices
---

# M-IMPORT 实施台账

> 执行台账，不写计划、只写已经存在的东西。判据在 `V0-DETAIL-IMPORT-001`，
> 设计在 `design.html`。

## 总览 {#overview}

- 切片数：**6**，全部实现于 `src-tauri/`
- 用例：`cargo test --test import` 全绿
- 端到端：`.he/harness/CASE_STATUS.md`（8 个案例）
- 设计：`V0-DESIGN-IMPORT-001`

## 批次 {#batches}

| 批次 | 切片 | 出口 |
|:--|:--|:--|
| B1 | SLICE-IMPORT-01、SLICE-IMPORT-02 | 该批用例全绿 |
| B2 | SLICE-IMPORT-03、SLICE-IMPORT-04、SLICE-IMPORT-05、SLICE-IMPORT-06 | 该批用例全绿 + 端到端案例通过 |

## 任务 {#tasks}

| 切片 | 代码落点 | 用例 | harness | 状态 |
|:--|:--|:--|:--|:--|
| <code>SLICE-IMPORT-01</code> | `src-tauri/src/domain/import/validate.rs` | `import_01` | — | 已完成 |
| <code>SLICE-IMPORT-02</code> | `src-tauri/src/domain/import/normalize.rs` | `import_02` | `FR-006-dirty-normalisation` | 已完成 |
| <code>SLICE-IMPORT-03</code> | `src-tauri/src/domain/import/validate.rs` | `import_03` | — | 已完成 |
| <code>SLICE-IMPORT-04</code> | `src-tauri/src/domain/import/commit.rs` | `import_04` | — | 已完成 |
| <code>SLICE-IMPORT-05</code> | `src-tauri/src/domain/import/commit.rs` | `import_05` | `FR-005-import-idempotent` | 已完成 |
| <code>SLICE-IMPORT-06</code> | `src-tauri/src/domain/import/commit.rs` | `import_06` | — | 已完成 |

## 门禁 {#gates}

| 门禁 | 命令 | 最近结果 |
|:--|:--|:--|
| 单元/集成 | `cd src-tauri && cargo test --test import` | 全绿 |
| 端到端 | `python3 .he/harness/scripts/harness.py run all` | 8/8 通过 |
| 反恒真 | `python3 .he/harness/scripts/negative_control.py` | 4/4 改坏→翻红→复绿 |
| 文档 | `ddd_lint.py` / `doc_structure.py` | 0 FAIL |

## 偏差 {#drift}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 无 | — | — |

## 变更记录 {#changelog}

| 日期 | 变更 |
|:--|:--|
| 2026-12-11 | 6 片全部实现并通过用例与端到端验证 |

## 已知边界

- **Excel 解析未接入**：`calamine` 不可得（执行环境无法访问 crates.io）。
  导入链路用 CSV 代替 `reader` 一层，其下全部为真实实现。
- **xlsx 导出未接入**：同上；CSV 导出（BOM / 转义 / 列定义）为真实实现。
- **加密为临时方案**：备份用 SHA-256 密钥流 + HMAC-SHA256，满足离线与篡改必拒，
  但不是受审加密库；集成期须替换为 AES-256-GCM。
- **Tauri 外壳与 Vue 界面未构建**：依赖 npm/crates 生态不可达。
  命令层以 `src-tauri/src/bin/folu.rs` 的 CLI 形式存在，是用例调用的同一入口。
