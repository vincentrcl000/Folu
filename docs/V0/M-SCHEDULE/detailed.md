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

> 本文件的切片清单必须与 `V0-DESIGN-SCHEDULE-001#slices` **完全一致**。
>
> 本模块是**纯函数式的日期推理**：不持有连接、不发 SQL、不读系统时钟以外的外部状态
> （「今天」由调用方传入，便于用例构造）。写库一律交给 M-STORE。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|
| <code>SLICE-SCHED-01</code> | §9.1 | 模板与节点模型、间隔「月/年 → 天数」折算 |
| <code>SLICE-SCHED-02</code> | §9.2 | 到期日推算的唯一实现与反向重算校验 |
| <code>SLICE-SCHED-03</code> | §9.3 | 任务生成与四元组预览 |
| <code>SLICE-SCHED-04</code> | §9.4 | 下一周期推算（plan / actual）与改期留痕 |
| <code>SLICE-SCHED-05</code> | §9.5 | 结束随访与推导链导出 |

### 9.1 SLICE-SCHED-01 — 模板与节点模型 {#slice-sched-01}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/template.rs`）

```rust
pub struct Template { pub uuid: Uuid, pub name: String, pub basis: Option<String>,
                      pub is_active: bool }

pub struct TemplateNode {
    pub uuid: Uuid,
    pub template_uuid: Uuid,
    pub seq: i32,
    pub offset_days: i32,   // 唯一真值源
    pub task_kind: TaskKind,
    pub script: Option<String>,
}

/// 医生在界面上填的东西：可以是「3 个月」，也可以是「90 天」。
pub enum Interval {
    Days(i32),
    Weeks(i32),
    Months(i32),
    Years(i32),
}
```

**接口**

```rust
impl Interval {
    /// 折算成天数。**不接收基准日**：本项目的口径是固定系数（见下），
    /// 一旦签名里出现 `anchor`，实现者就会自然地按自然月去算，折算就此二义。
    /// 将来真要日历语义，是新增 `to_days_calendar(anchor)`，不是给这个函数加参数。
    pub fn to_days(self) -> Result<i32, ScheduleError>;
    /// 回显用：把已存的天数反解成医生能读懂的说法。
    pub fn describe_days(days: i32) -> String;
}

pub fn nodes_of(template: &Template) -> Vec<TemplateNode>;   // 按 seq 升序
```

**折算规则（一次性、固定系数）**

| 输入 | offset_days | 回显 |
|:--|:--|:--|
| `Days(n)` | `n` | `n 天` |
| `Weeks(w)` | `w * 7` | `w 周（= w×7 天）` |
| `Months(m)` | `m * 30` | `m 个月（按 90 天/3 个月折算，实为 m×30 天）` |
| `Years(y)` | `y * 365` | `y 年（按 y×365 天折算）` |

**算法步 — `to_days`**

1. `Days(n)`：`n < 0` → `ScheduleError::NegativeInterval`；否则返回 `n`。
2. `Weeks(w)` / `Months(m)` / `Years(y)`：先校验 `>= 0`，再乘固定系数（7 / 30 / 365）。
3. 结果超过 `MAX_OFFSET_DAYS = 3650`（10 年）→ `ScheduleError::IntervalTooLarge`。

**为什么固定系数而不按日历月**：月长不等，`1 月 31 日 + 1 个月` 有二义。固定折算把二义
消除在写入时，`offset_days` 之后就是纯整数加法。代价是「3 个月」实际是 90 天而非
「3 个自然月后的同日」；这个偏差在界面上**逐条明示**，不让医生以为它跟着日历走（D-03）。

#### Quality-Attribute Handling

- **INV-SLICE-SCHED-01-3**：`Weeks(3).to_days() == 21`，且与 `Days(21)` 相等（两种填法同一日期）。
- **NEG-SLICE-SCHED-01-3**：把 `Weeks` 折算成 `w * 30` 后，3 周 ≠ 21 天，断言报红。
- **INV-SLICE-SCHED-01-1**：任何 `Interval` 折算出的 `offset_days >= 0` 且 `<= MAX_OFFSET_DAYS`。
- **NEG-SLICE-SCHED-01-1**：传入 `Months(-1)` 或 `Days(4000)`，`to_days` 必须返回错误而不是回绕/截断。
- **INV-SLICE-SCHED-01-2**：`describe_days(90)` 的输出**同时**含「90 天」，不能只说「3 个月」。
- **NEG-SLICE-SCHED-01-2**：把 `describe_days` 改成只输出「3 个月」后，断言「输出含 `90`」必须报红 —— 否则医生无从判断折算结果。
- **RED**：`cargo test --test sched_interval` 的 `months_are_folded_to_fixed_days` 先红。
- **边界**：`Days(0)`（当天）；`Months(36)`（3 年 = 1080 天）；同一模板内 `seq` 不连续（允许，按 seq 升序执行）。

### 9.2 SLICE-SCHED-02 — 到期日推算的唯一实现 {#slice-sched-02}

#### Implementation Spec

**接口**（`src-tauri/src/domain/schedule.rs`）

```rust
/// 到期日的**唯一**计算入口。全项目不得有第二个 `base_date + offset` 的实现。
pub fn due_date(base_date: NaiveDate, offset_days: i32) -> NaiveDate;

/// 反向自证：用存下来的四要素重算，并与库中的 due_date 比较。
pub fn verify(task: &TaskFacts) -> Result<(), ScheduleError>;

pub struct TaskFacts {
    pub base_date: NaiveDate,
    pub offset_days: i32,
    pub due_date: NaiveDate,
    pub base_mode: BaseMode,
    pub origin: Option<String>,
}
```

**算法步**

1. `due_date = base_date + chrono::Duration::days(offset_days as i64)`。
2. `verify`：`due_date(f.base_date, f.offset_days) == f.due_date`，否则
   `ScheduleError::InvariantBroken { expected, actual }`。
3. `verify` **不**读 `template_node`：`offset_days` 在任务生成时已复制进 task（见 §9.3），
   模板日后被改不影响既有任务的复算。这是架构不变量 1 的落点。

**为什么单独成片**：这条等式一旦在第二处被重写（比如某个查询里直接
`date(base_date, '+' || offset_days || ' days')`），INV 就失去单一真值源，
「可解释性」变成两个算法互相背书。

#### Quality-Attribute Handling

- **INV-SLICE-SCHED-02-1**：对任意 `(base_date, offset_days)`，`verify` 在 `due_date` 取自 `due_date()` 时必返回 `Ok`。
- **NEG-SLICE-SCHED-02-1**：把 `due_date` 手工 +1 天后 `verify` 必须返回 `InvariantBroken`，且错误里带上期望值与实际值。
- **INV-SLICE-SCHED-02-2**：`verify` 的结果与 `template_node.offset_days` 的当前值**无关**（只依赖 task 上的快照）。
- **NEG-SLICE-SCHED-02-2**：把 `verify` 改成读 `template_node` 后，改模板间隔再校验既有任务必须报红 —— 证明快照是必要的。
- **RED**：`cargo test --test sched_due` 的 `verify_detects_hand_edited_date` 先红。
- **边界**：`offset_days = 0`；闰日（2 月 29 日 + 365 天）；跨 DST（本项目只存日期，不涉时刻）。

### 9.3 SLICE-SCHED-03 — 任务生成与预览 {#slice-sched-03}

#### Implementation Spec

**接口**

```rust
pub struct GenerateRequest {
    pub visit: VisitFacts,          // visit_date / visit_type / patient_uuid
    pub template: Template,
    pub base_date: NaiveDate,       // 默认 = visit_date，可改
    pub overrides: HashMap<i32, NaiveDate>,  // 按 node_seq 逐条改到期日
}

pub struct DraftTask {             // 预览行，也是交给 M-STORE 的对象
    pub node_seq: i32,
    pub offset_days: i32,
    pub base_date: NaiveDate,
    pub base_mode: BaseMode,
    pub due_date: NaiveDate,
    pub task_kind: TaskKind,
    pub template_name: String,     // 快照
    pub explain: String,           // 「2026-01-05 + 90 天 = 2026-04-05」
}

pub fn generate(req: &GenerateRequest) -> Result<Vec<DraftTask>, ScheduleError>;
```

**算法步**

1. 取 `nodes_of(template)`，按 `seq` 升序。
2. `base_date` 默认 `visit.visit_date`；若 `req.base_date` 显式给出则用之（例如 Hp 根除后复查的基准是「治疗结束日」）。
3. 对每个节点：`offset_days = node.offset_days`；`due = overrides.get(seq).copied().unwrap_or_else(|| due_date(base_date, offset_days))`。
4. **逐条 override 只改 `due_date`，不改 `offset_days`**：若医生把某条改到与公式不符的日期，
   该条的 `offset_days` 重算为 `due - base_date` 的天数（保证等式仍成立），并在 `explain`
   里注明「手工调整」。这一步是 §9.2 等式的守门人。
5. 生成 `explain` 字符串：`"{base_date} + {offset_days} 天 = {due}"`。
6. 返回 `Vec<DraftTask>`，**不写库**。写库由 M-STORE `insert_many` 执行。

**接口边界**：本函数产出 `DraftTask`；调用方（M-IMPORT / UI）确认预览后才交给 M-STORE。
预览与提交之间不得重新计算 —— 提交的就是预览过的那批对象。

#### Quality-Attribute Handling

- **INV-SLICE-SCHED-03-1**：每个 `DraftTask` 满足 `due_date == base_date + offset_days`（含手工调整项）。
- **NEG-SLICE-SCHED-03-1**：把第 4 步改成「只改 due_date 不改 offset_days」后，手工调整过的任务必须违反等式，`verify` 报红。
- **INV-SLICE-SCHED-03-2**：`generate` 的返回条数等于模板节点数，且 `node_seq` 集合与模板一致。
- **NEG-SLICE-SCHED-03-2**：删掉一个模板节点后重新生成，返回条数必须随之减 1 —— 证明条数是算出来的，不是写死的。
- **INV-SLICE-SCHED-03-3**：提交给 M-STORE 的对象与预览对象逐字段相等（除 uuid）。
- **NEG-SLICE-SCHED-03-3**：在提交前重新调用 `generate` 并用新结果提交，若两次结果不同，用例必须能发现 —— 为此在 `explain` 后追加 `preview_id`（`Uuid`），提交时校验同一个 id。
- **RED**：`cargo test --test sched_generate` 的 `manual_override_keeps_equation` 先红。
- **边界**：模板只有 1 个节点；`overrides` 指向不存在的 `node_seq`（忽略并告警）；`base_date` 晚于 `visit_date`。

### 9.4 SLICE-SCHED-04 — 下一周期推算与改期留痕 {#slice-sched-04}

#### Implementation Spec

**接口**

```rust
pub enum BaseMode { Plan, Actual }

pub struct NextRequest {
    pub prev_task: TaskFacts,
    pub record: RecordFacts,        // contact_date / connect_status
    pub next_node: TemplateNode,
    pub base_mode: BaseMode,        // 全局默认来自配置，可被单任务覆盖
}

pub fn next_task(req: &NextRequest) -> Result<NextDraft, ScheduleError>;

pub struct NextDraft {
    pub base_date: NaiveDate,
    pub offset_days: i32,
    pub due_date: NaiveDate,
    pub base_mode: BaseMode,
    pub explain: String,
}
```

**算法步 — 基准日的选择（FR-010）**

1. 若 `record.connect_status != Connected`（未接通 / 号码错误 / 拒访）：
   **不走本公式**，由 §9.5 的 `redial` 处理。

   > **调用约定**：调用方（M-FOLLOWUP）必须**先按 `connect_status` 分派**
   > ——`Connected` 才调 `next_task`，其余调 `redial`。本函数返回到这里的
   > `NotApplicable` 是**编程错误护栏**，不是正常控制流；用错误类型表达正常分支
   > 会让调用方把「未接通」当成失败处理（从而丢掉一条本该重拨的任务）。
2. `BaseMode::Plan` → `base_date = prev_task.due_date`（上次**应访日**）。
3. `BaseMode::Actual` → `base_date = record.contact_date`（本次**实际**回访日）。
4. `due_date = base_date + next_node.offset_days`。
5. `explain`：`"{口径}：基准 {base_date} + {offset_days} 天 = {due}"`，口径写成「按计划（上次应访日）」或「按实际（本次回访日）」。

**算法步 — 改期（`reschedule`）**

```rust
pub struct Reschedule { pub task_uuid: Uuid, pub new_due: NaiveDate,
                        pub at: DateTime<Utc>, pub reason: Option<String> }

pub fn reschedule(task: &TaskFacts, rs: &Reschedule) -> RescheduleDraft;
pub struct RescheduleDraft {
    pub new_base_date: NaiveDate,   // = new_due - offset_days
    pub new_due: NaiveDate,
    pub original_date: NaiveDate,   // 记入 task_reschedule
}
```

1. `new_base_date = rs.new_due - task.offset_days`。
2. 返回 `RescheduleDraft`；由 M-STORE 在**同一事务**内：`UPDATE task SET base_date = new_base_date, due_date = new_due` 且 `INSERT INTO task_reschedule(original_date = task.due_date, new_date = new_due, ...)`。
3. **不动 `offset_days`**：等式与间隔语义都保住，只有基准平移。
4. 原 `base_date` 可由 `original_date - offset_days` 反推（架构不变量 1 的可追溯性来源）。

#### Quality-Attribute Handling

- **INV-SLICE-SCHED-04-1**：`BaseMode::Plan` 与 `BaseMode::Actual` 在「逾期 10 天才回访」的用例上给出**不同**的 `due_date`。
- **NEG-SLICE-SCHED-04-1**：把两种口径实现成同一个表达式（都用 `contact_date`）后，该用例的两个 `due_date` 必须相等，断言「不相等」报红。
- **INV-SLICE-SCHED-04-2**：改期后 `new_base_date + offset_days == new_due`。
- **NEG-SLICE-SCHED-04-2**：把改期实现成「只改 due_date」后，`verify` 对改期后的任务必须报 `InvariantBroken`。
- **INV-SLICE-SCHED-04-3**：`original_date - offset_days` 能反推出改期前的 `base_date`。
- **NEG-SLICE-SCHED-04-3**：把 `task_reschedule.original_date` 记成 `new_due` 后，反推结果必须与改期前基准不等，用例报红。
- **RED**：`cargo test --test sched_next` 的 `plan_and_actual_differ_on_late_visit` 先红。
- **边界**：`overdue` 但 `contact_date == due_date`（两口径相同，属正常）；改期到过去（允许，成为逾期）；连续改期 3 次（`task_reschedule` 3 行，`explain` 全部列出）。

### 9.5 SLICE-SCHED-05 — 结束随访与推导链导出 {#slice-sched-05}

#### Implementation Spec

**接口**

```rust
/// 非接通分支：固定次日重拨，临床字段不参与。
pub fn redial(prev_task: &TaskFacts, contact_date: NaiveDate) -> NextDraft;

pub enum Closeout { End, Continue }

/// 结束随访：本链不再产生后继。
pub fn closeout(task: &TaskFacts) -> CloseoutResult;   // next: None

/// 推导链导出（NFR-007）。
pub struct Explanation {
    pub template_name: String,
    pub node_seq: i32,
    pub base_date: NaiveDate,
    pub offset_days: i32,
    pub due_date: NaiveDate,
    pub base_mode: BaseMode,
    pub reschedules: Vec<RescheduleRow>,
    pub rendered: String,       // 人读的一行
}

pub fn explain(task: &TaskFacts, reschedules: &[RescheduleRow]) -> Explanation;
```

**算法步 — `redial`**

1. `base_date = contact_date`，`offset_days = 1`，`due_date = contact_date + 1`。
2. `explain`：`"未接通：次日重拨（{contact_date} + 1 天）"`。
3. 临床字段（症状 / 依从性 / 是否复诊）一律为空，不写入 record 的这些列。

**算法步 — `closeout`**

1. 返回 `CloseoutResult { next: None }`；由 M-STORE 的 `register_followup(next_task = None)` 落地。
2. 该链后续再登记：`register_followup` 找不到 `pending` 任务 → `TaskNotPending`，登记被拒。

**算法步 — `explain`**

1. 按 `reschedules` 的 `changed_at` 升序拼接：初始 `"{base} + {off} = {due}"`，
   之后每条追加 `"→ 改期 {original} → {new}（{reason}）"`。
2. `rendered` 必须是**自足**的一行：不含「见上文」「参照」这类需要上下文的词。
3. 导出时 `task_reschedule` 条数必须与 `reschedules.len()` 相等（不得只取最后一条）。

#### Quality-Attribute Handling

- **INV-SLICE-SCHED-05-1**：`redial` 的 `offset_days` 恒为 1，且 `due_date == contact_date + 1`。
- **NEG-SLICE-SCHED-05-1**：把 `redial` 改成「按模板间隔」后，未接通用例的 `due_date` 必须不等于次日，断言报红。
- **INV-SLICE-SCHED-05-2**：`closeout` 之后该链不存在 `pending` 任务（后继为 0）。
- **NEG-SLICE-SCHED-05-2**：结束随访后仍尝试派发新任务，M-STORE 必须返回 `TaskNotPending`；若返回 `Ok`，用例报红。
- **INV-SLICE-SCHED-05-3**：`explain().reschedules.len()` 等于 `task_reschedule` 的实际行数。
- **NEG-SLICE-SCHED-05-3**：改期 3 次后把导出实现成只取最后一条，条数断言必须报红。
- **INV-SLICE-SCHED-05-4**：`rendered` 含 `template_name`、`node_seq`、`base_date`、`offset_days`、`due_date`、`base_mode` 六个要素。
- **NEG-SLICE-SCHED-05-4**：从 `rendered` 里删掉 `base_mode` 后，要素齐全断言必须报红 —— 否则「按计划/按实际」的差异又变成口述。
- **RED**：`cargo test --test sched_closeout` 的 `explain_lists_every_reschedule` 先红。
- **边界**：从未改期的任务（`reschedules` 为空，`rendered` 只有初始一行）；未接通连续 3 次（三次 redial，第三次仍为次日）；结束随访后再导入同一患者新就诊（新 visit → 新链，不受旧链结束影响）。

## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
