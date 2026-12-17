---
knowledge_id: V0-PLAN-FOLLOWUP-001
version: 0.1.0
status: draft
review_status: pending
category: dev-plan
phase: M-FOLLOWUP 回访执行
implementation_status: done
owner: 医生（使用者本人）
last_updated: 2026-12-11
depends_on: V0-DETAIL-FOLLOWUP-001#slices
---

# M-FOLLOWUP 实施台账

> 执行台账，不写计划、只写已经存在的东西。判据在 `V0-DETAIL-FOLLOWUP-001`，
> 设计在 `design.html`。

## 总览 {#overview}

- 切片数：**6**，全部实现于 `src-tauri/`
- 用例：`cargo test --test followup` 全绿
- 端到端：`.he/harness/CASE_STATUS.md`（8 个案例）
- 设计：`V0-DESIGN-FOLLOWUP-001`

## 批次 {#batches}

| 批次 | 切片 | 出口 |
|:--|:--|:--|
| B1 | SLICE-FOLLOW-01、SLICE-FOLLOW-02 | 该批用例全绿 |
| B2 | SLICE-FOLLOW-03、SLICE-FOLLOW-04、SLICE-FOLLOW-05、SLICE-FOLLOW-06 | 该批用例全绿 + 端到端案例通过 |

## 任务 {#tasks}

| 切片 | 代码落点 | 用例 | harness | 状态 |
|:--|:--|:--|:--|:--|
| <code>SLICE-FOLLOW-01</code> | `src-tauri/src/domain/followup.rs` | `follow_01` | `FR-008-bucket-split` | 已完成 |
| <code>SLICE-FOLLOW-02</code> | `src-tauri/src/domain/reminder.rs` | `follow_02` | `FR-008-bucket-split` | 已完成 |
| <code>SLICE-FOLLOW-03</code> | `src-tauri/src/domain/followup.rs` | `follow_03` | `FR-009-register-closure` | 已完成 |
| <code>SLICE-FOLLOW-04</code> | `src-tauri/src/domain/followup.rs`<br>`src-tauri/src/store/record.rs` | `follow_04` | `FR-009-register-closure` | 已完成 |
| <code>SLICE-FOLLOW-05</code> | `src-tauri/src/domain/followup.rs`<br>`src-tauri/src/bin/folu.rs` | `follow_05` | `FR-009-register-closure` | 已完成 |
| <code>SLICE-FOLLOW-06</code> | `src-tauri/src/commands.rs`（`patient_timeline`）<br>`src/views/PatientTimeline.vue` | `follow_06` | — | 已完成 |


## 前端落点 {#frontend}

| 文件 | 承担什么 |
|:--|:--|
| `src/views/TaskListView.vue` | 今日 / 逾期 / 未来三桶 + 内联登记表单 |
| `src/views/PatientTimeline.vue` | 按就诊链分组的病历流（FR-012） |
| `src/App.vue` | 侧栏导航、角标、跨天检测（全模块共用） |
| `src/api.ts` | IPC 契约（类型与 Rust DTO 一一对应）（全模块共用） |
| `src/styles.css` | 设计系统：纸感底色、衬线标题、等宽数字、逾期暗红（全模块共用） |
## 门禁 {#gates}

| 门禁 | 命令 | 最近结果 |
|:--|:--|:--|
| 单元/集成 | `cd src-tauri && cargo test --test followup` | 全绿 |
| 端到端 | `python3 .he/harness/scripts/harness.py run all` | 8/8 通过 |
| 反恒真 | `python3 .he/harness/scripts/negative_control.py` | 4/4 改坏→翻红→复绿 |
| 文档 | `ddd_lint.py` / `doc_structure.py` | 0 FAIL |

## 偏差 {#drift}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| d-1 | 「登记后生成下一周期」与「预生成全部节点」冲突，撞唯一索引 | design-fix | 下一节点已存在时只关当前任务；见 `detailed.md` 偏差登记与 `state.json` DR-002 |

## 变更记录 {#changelog}

| 日期 | 变更 |
|:--|:--|
| 2026-12-11 | 6 片全部实现并通过用例与端到端验证 |

## 已知边界

- **无**。此前登记的三条边界（xlsx 解析、xlsx 导出、受审加密）都已解决：
  - 导入读表走 `calamine`，直接读 xlsx / xls 二进制；
  - 导出走 `rust_xlsxwriter`，xlsx 与 csv 双格式（csv 带 UTF-8 BOM）；
  - 备份用 `aes-gcm`（AES-256-GCM）加密 + `argon2` 派生密钥，替代了临时的
    SHA-256 密钥流方案。
- **平台范围**：Windows 为主平台（spec NFR-001）。代码已做跨平台改造：数据目录按平台解析、
  SQLite 用 `libsqlite3-sys` bundled 静态编译（Windows 无系统 libsqlite3）、字体栈含 Windows 字体、
  窗口启动默认最大化、提供 `icon.ico`。**在 macOS 上构建与验证**；Windows 安装包由 GitHub Actions
  在 `windows-latest` 上自动产出（`.github/workflows/windows-build.yml`：push main / PR 跑类型检查 +
  `cargo test` + `npm run tauri build`，产物 `.msi` + NSIS `.exe` 上传为 Artifact；push `v*` tag
  额外创建 Release 挂上两个安装包）。本机无法交叉编译 Windows 安装包。
