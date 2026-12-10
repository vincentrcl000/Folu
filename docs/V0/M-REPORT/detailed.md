---
knowledge_id: V0-DETAIL-REPORT-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-REPORT 检索与报表
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-01
depends_on: V0-DESIGN-REPORT-001#slices
---

# V0-DETAIL-REPORT-001 详细设计：检索与报表

> 本文件的切片清单必须与 `V0-DESIGN-REPORT-001#slices` **完全一致**；每片的块锚点与树里的
> `detail` 节点、`design.html` 的切片 id 是同一个值（小写）。
>
> **本文件当前只有骨架**：`Implementation Spec` 与 `Quality-Attribute Handling` 待 D4
> 逐片填写。填不满的切片不算完成 —— D4 的出口门禁要求每片含两个子节且每条 `INV-` 有配对 `NEG-`。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|| <code>SLICE-REPORT-01</code> | §9.1 | 检索与筛选：姓名 / 手机号 / 诊断 / 随访状态 / 到期区间的组合查询，条件语义集中定义在 <code>query.rs</code> |
| <code>SLICE-REPORT-02</code> | §9.2 | 导出：①回访结果（xlsx / csv，列与 FR-009 表单字段一致，附病人基本信息与所属就诊）；②<strong>待访清单</strong>为单独文件（供打印分发）；③csv 写 UTF-8 BOM |
| <code>SLICE-REPORT-03</code> | §9.3 | 统计口径的唯一实现：本月应访 / 已访 / 失访、按病种分布；口径写在 <code>stats.rs</code> 一处 |
| <code>SLICE-REPORT-04</code> | §9.4 | 统计与检索的界面：检索表单与结果表、统计视图与口径说明 |
| <code>SLICE-REPORT-05</code> | §9.5 | 只读边界与性能下限：本模块不得写任何业务表；检索与统计在既定数据量下满足 NFR-005 响应时间 |

### 9.1 SLICE-REPORT-01 — 检索与筛选：姓名 / 手机号 / 诊断 / 随访状态 / 到期区间的组合查询，条件语义集中定义在 <code>query.rs</code> {#slice-report-01}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-report-01-1` 与其配对 `NEG-slice-report-01-1`、`RED` 命令、边界。）

### 9.2 SLICE-REPORT-02 — 导出：①回访结果（xlsx / csv，列与 FR-009 表单字段一致，附病人基本信息与所属就诊）；②<strong>待访清单</strong>为单独文件（供打印分发）；③csv 写 UTF-8 BOM {#slice-report-02}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-report-02-1` 与其配对 `NEG-slice-report-02-1`、`RED` 命令、边界。）

### 9.3 SLICE-REPORT-03 — 统计口径的唯一实现：本月应访 / 已访 / 失访、按病种分布；口径写在 <code>stats.rs</code> 一处 {#slice-report-03}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-report-03-1` 与其配对 `NEG-slice-report-03-1`、`RED` 命令、边界。）

### 9.4 SLICE-REPORT-04 — 统计与检索的界面：检索表单与结果表、统计视图与口径说明 {#slice-report-04}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-report-04-1` 与其配对 `NEG-slice-report-04-1`、`RED` 命令、边界。）

### 9.5 SLICE-REPORT-05 — 只读边界与性能下限：本模块不得写任何业务表；检索与统计在既定数据量下满足 NFR-005 响应时间 {#slice-report-05}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-report-05-1` 与其配对 `NEG-slice-report-05-1`、`RED` 命令、边界。）
## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
