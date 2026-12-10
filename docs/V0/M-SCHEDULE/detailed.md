---
knowledge_id: V0-DETAIL-SCHEDULE-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-SCHEDULE 排期引擎
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-01
depends_on: V0-DESIGN-SCHEDULE-001#slices
---

# V0-DETAIL-SCHEDULE-001 详细设计：排期引擎

> 本文件的切片清单必须与 `V0-DESIGN-SCHEDULE-001#slices` **完全一致**；每片的块锚点与树里的
> `detail` 节点、`design.html` 的切片 id 是同一个值（小写）。
>
> **本文件当前只有骨架**：`Implementation Spec` 与 `Quality-Attribute Handling` 待 D4
> 逐片填写。填不满的切片不算完成 —— D4 的出口门禁要求每片含两个子节且每条 `INV-` 有配对 `NEG-`。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|| <code>SLICE-SCHED-01</code> | §9.1 | 模板与节点模型：<code>template</code> / <code>template_node</code> 的领域类型、节点序列、间隔「N 个月 / N 年 → 天数」的一次性折算与回显 |
| <code>SLICE-SCHED-02</code> | §9.2 | 到期日推算的<strong>唯一实现</strong>：<code>due_date = base_date + offset_days</code> 的纯函数，含反向重算校验 |
| <code>SLICE-SCHED-03</code> | §9.3 | 任务生成：一次 visit 应用一个模板 → 生成 1..N 个任务；生成前预览「基准日 + 间隔 = 到期日」四元组，支持逐条改后确认 |
| <code>SLICE-SCHED-04</code> | §9.4 | 下一周期推算与改期留痕：<code>base_mode</code> 两种口径（按计划 / 按实际）、改期时重设 <code>base_date</code> 并追加 <code>task_reschedule</code> |
| <code>SLICE-SCHED-05</code> | §9.5 | 结束随访与推导链导出：结束后继任务为 0、后续登记被拒；导出「模板 → 节点 → 基准日 → 间隔 → 改期历史」 |

### 9.1 SLICE-SCHED-01 — 模板与节点模型：<code>template</code> / <code>template_node</code> 的领域类型、节点序列、间隔「N 个月 / N 年 → 天数」的一次性折算与回显 {#slice-sched-01}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-sched-01-1` 与其配对 `NEG-slice-sched-01-1`、`RED` 命令、边界。）

### 9.2 SLICE-SCHED-02 — 到期日推算的<strong>唯一实现</strong>：<code>due_date = base_date + offset_days</code> 的纯函数，含反向重算校验 {#slice-sched-02}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-sched-02-1` 与其配对 `NEG-slice-sched-02-1`、`RED` 命令、边界。）

### 9.3 SLICE-SCHED-03 — 任务生成：一次 visit 应用一个模板 → 生成 1..N 个任务；生成前预览「基准日 + 间隔 = 到期日」四元组，支持逐条改后确认 {#slice-sched-03}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-sched-03-1` 与其配对 `NEG-slice-sched-03-1`、`RED` 命令、边界。）

### 9.4 SLICE-SCHED-04 — 下一周期推算与改期留痕：<code>base_mode</code> 两种口径（按计划 / 按实际）、改期时重设 <code>base_date</code> 并追加 <code>task_reschedule</code> {#slice-sched-04}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-sched-04-1` 与其配对 `NEG-slice-sched-04-1`、`RED` 命令、边界。）

### 9.5 SLICE-SCHED-05 — 结束随访与推导链导出：结束后继任务为 0、后续登记被拒；导出「模板 → 节点 → 基准日 → 间隔 → 改期历史」 {#slice-sched-05}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-sched-05-1` 与其配对 `NEG-slice-sched-05-1`、`RED` 命令、边界。）
## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
