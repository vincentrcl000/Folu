---
knowledge_id: V0-DETAIL-STORE-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-STORE 存储与迁移
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-01
depends_on: V0-DESIGN-STORE-001#slices
---

# V0-DETAIL-STORE-001 详细设计：存储与迁移

> 本文件的切片清单必须与 `V0-DESIGN-STORE-001#slices` **完全一致**；每片的块锚点与树里的
> `detail` 节点、`design.html` 的切片 id 是同一个值（小写）。
>
> **本文件当前只有骨架**：`Implementation Spec` 与 `Quality-Attribute Handling` 待 D4
> 逐片填写。填不满的切片不算完成 —— D4 的出口门禁要求每片含两个子节且每条 `INV-` 有配对 `NEG-`。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|| <code>SLICE-STORE-01</code> | §9.1 | schema 与迁移骨架：六张业务表 + <code>task_reschedule</code> + <code>local_reminder_state</code> 的 DDL、迁移版本表、六张业务表公共字段（uuid / updated_at / deleted_at） |
| <code>SLICE-STORE-02</code> | §9.2 | patient / visit repository：唯一键约束（手机号部分索引、姓名+生日兜底、visit 三元组）、软删过滤、visit 作废级联 |
| <code>SLICE-STORE-03</code> | §9.3 | template / template_node / task 三个 repository：节点序列读取、任务按 <code>(status, due_date)</code> 查询、<code>(visit,template,node_seq)</code> 唯一 |
| <code>SLICE-STORE-04</code> | §9.4 | record repository 与事务原语：单事务内「写 record + 关旧 task + 生成新 task」的边界实现 |
| <code>SLICE-STORE-05</code> | §9.5 | 数据保全：快照打包（库 + 元信息 + 校验和）与<strong>默认加密</strong>、还原前的版本兼容检查与篡改检测、数据库文件落在用户数据目录、<code>clear_all_data</code> 清空全部数据（需二次确认） |

### 9.1 SLICE-STORE-01 — schema 与迁移骨架：六张业务表 + <code>task_reschedule</code> + <code>local_reminder_state</code> 的 DDL、迁移版本表、六张业务表公共字段（uuid / updated_at / deleted_at） {#slice-store-01}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-store-01-1` 与其配对 `NEG-slice-store-01-1`、`RED` 命令、边界。）

### 9.2 SLICE-STORE-02 — patient / visit repository：唯一键约束（手机号部分索引、姓名+生日兜底、visit 三元组）、软删过滤、visit 作废级联 {#slice-store-02}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-store-02-1` 与其配对 `NEG-slice-store-02-1`、`RED` 命令、边界。）

### 9.3 SLICE-STORE-03 — template / template_node / task 三个 repository：节点序列读取、任务按 <code>(status, due_date)</code> 查询、<code>(visit,template,node_seq)</code> 唯一 {#slice-store-03}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-store-03-1` 与其配对 `NEG-slice-store-03-1`、`RED` 命令、边界。）

### 9.4 SLICE-STORE-04 — record repository 与事务原语：单事务内「写 record + 关旧 task + 生成新 task」的边界实现 {#slice-store-04}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-store-04-1` 与其配对 `NEG-slice-store-04-1`、`RED` 命令、边界。）

### 9.5 SLICE-STORE-05 — 数据保全：快照打包（库 + 元信息 + 校验和）与<strong>默认加密</strong>、还原前的版本兼容检查与篡改检测、数据库文件落在用户数据目录、<code>clear_all_data</code> 清空全部数据（需二次确认） {#slice-store-05}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-store-05-1` 与其配对 `NEG-slice-store-05-1`、`RED` 命令、边界。）
## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
