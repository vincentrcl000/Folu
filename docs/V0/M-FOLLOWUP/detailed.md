---
knowledge_id: V0-DETAIL-FOLLOWUP-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-FOLLOWUP 回访执行
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-01
depends_on: V0-DESIGN-FOLLOWUP-001#slices
---

# V0-DETAIL-FOLLOWUP-001 详细设计：回访执行

> 本文件的切片清单必须与 `V0-DESIGN-FOLLOWUP-001#slices` **完全一致**；每片的块锚点与树里的
> `detail` 节点、`design.html` 的切片 id 是同一个值（小写）。
>
> **本文件当前只有骨架**：`Implementation Spec` 与 `Quality-Attribute Handling` 待 D4
> 逐片填写。填不满的切片不算完成 —— D4 的出口门禁要求每片含两个子节且每条 `INV-` 有配对 `NEG-`。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|| <code>SLICE-FOLLOW-01</code> | §9.1 | 待回访清单：今日待办 / 逾期 / 未来 N 天三个视图，逾期单独标红 |
| <code>SLICE-FOLLOW-02</code> | §9.2 | 到期提醒：启动时今日待办汇总弹窗 + 托盘常驻角标（最小化到托盘不退出）、跨天检测重算、稍后（10 分钟 / 1 小时 / 明天）与静音；提醒状态的读写经 M-STORE 的 <code>local_reminder_state</code> repository |
| <code>SLICE-FOLLOW-03</code> | §9.3 | 回访登记表单：接通状态（接通 / 未接通 / 号码错误 / 拒访，一等地状态）、症状、用药依从、是否需复诊、结论、话术 |
| <code>SLICE-FOLLOW-04</code> | §9.4 | 登记保存的单事务编排：写 record → 原 task 置已完成 → 调 M-SCHEDULE 算下一周期 → 写新 task |
| <code>SLICE-FOLLOW-05</code> | §9.5 | 反例路径：未接通分支固定次日重拨、拒访分支不生成临床任务、结束随访分支让后继为 0 |
| <code>SLICE-FOLLOW-06</code> | §9.6 | 病人时间线：同一病人的多次就诊与历次回访按时间合并展示，可横向看不同就诊链 |

### 9.1 SLICE-FOLLOW-01 — 待回访清单：今日待办 / 逾期 / 未来 N 天三个视图，逾期单独标红 {#slice-follow-01}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-01-1` 与其配对 `NEG-slice-follow-01-1`、`RED` 命令、边界。）

### 9.2 SLICE-FOLLOW-02 — 到期提醒：启动时今日待办汇总弹窗 + 托盘常驻角标（最小化到托盘不退出）、跨天检测重算、稍后（10 分钟 / 1 小时 / 明天）与静音；提醒状态的读写经 M-STORE 的 <code>local_reminder_state</code> repository {#slice-follow-02}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-02-1` 与其配对 `NEG-slice-follow-02-1`、`RED` 命令、边界。）

### 9.3 SLICE-FOLLOW-03 — 回访登记表单：接通状态（接通 / 未接通 / 号码错误 / 拒访，一等地状态）、症状、用药依从、是否需复诊、结论、话术 {#slice-follow-03}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-03-1` 与其配对 `NEG-slice-follow-03-1`、`RED` 命令、边界。）

### 9.4 SLICE-FOLLOW-04 — 登记保存的单事务编排：写 record → 原 task 置已完成 → 调 M-SCHEDULE 算下一周期 → 写新 task {#slice-follow-04}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-04-1` 与其配对 `NEG-slice-follow-04-1`、`RED` 命令、边界。）

### 9.5 SLICE-FOLLOW-05 — 反例路径：未接通分支固定次日重拨、拒访分支不生成临床任务、结束随访分支让后继为 0 {#slice-follow-05}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-05-1` 与其配对 `NEG-slice-follow-05-1`、`RED` 命令、边界。）

### 9.6 SLICE-FOLLOW-06 — 病人时间线：同一病人的多次就诊与历次回访按时间合并展示，可横向看不同就诊链 {#slice-follow-06}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-follow-06-1` 与其配对 `NEG-slice-follow-06-1`、`RED` 命令、边界。）
## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
