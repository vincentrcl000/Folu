---
knowledge_id: V0-DETAIL-FOLLOWUP-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-FOLLOWUP 回访执行
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-21
depends_on: V0-DESIGN-FOLLOWUP-001#slices
---

# V0-DETAIL-FOLLOWUP-001 详细设计：回访执行

> 本文件的切片清单必须与 `V0-DESIGN-FOLLOWUP-001#slices` **完全一致**。
>
> 本模块是医生**每天真正动手**的地方：看清单、被提醒、打电话、登记。它的失败模式不是
> 「算错」而是「悄悄少了一个患者」——所以每片都要能证明「没漏」。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|
| <code>SLICE-FOLLOW-01</code> | §9.1 | 待回访清单（今日 / 逾期 / 未来 N 天） |
| <code>SLICE-FOLLOW-02</code> | §9.2 | 到期提醒：启动汇总、托盘角标、跨天、稍后、静音 |
| <code>SLICE-FOLLOW-03</code> | §9.3 | 回访登记表单与一等的接通状态 |
| <code>SLICE-FOLLOW-04</code> | §9.4 | 登记保存的单事务编排 |
| <code>SLICE-FOLLOW-05</code> | §9.5 | 反例路径：未接通重拨 / 拒访 / 结束随访 |
| <code>SLICE-FOLLOW-06</code> | §9.6 | 患者时间线 || <code>SLICE-FOLLOW-07</code> | §9.7 | 回访时间填写组件与平台录入（检索页「录入回访时间」+ 回访录入页接入） |
| <code>SLICE-FOLLOW-08</code> | §9.8 | 回访登记新增 Hp 检测与病检两项（以及导出/时间线同步） |


### 9.1 SLICE-FOLLOW-01 — 待回访清单 {#slice-follow-01}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/followup.rs`）

```rust
pub enum Bucket { Today, Overdue, Upcoming }

pub struct TaskCard {
    pub task_uuid: Uuid,
    pub patient_name: String,     // 脱敏由界面决定，模型层给全名
    pub phone: Option<String>,
    pub visit_date: NaiveDate,
    pub due_date: NaiveDate,
    pub days_overdue: i64,        // Today 为 0，Upcoming 为负数
    pub template_name: String,
    pub node_seq: i32,
    pub task_kind: TaskKind,
}

pub struct TaskList { pub today: Vec<TaskCard>, pub overdue: Vec<TaskCard>,
                      pub upcoming: Vec<TaskCard>,
                      /// 回访队列：全部 pending 按 due_date 升序（含 7 天以外的未来任务）。
                      pub queue: Vec<TaskCard> }

pub fn list(today: NaiveDate, horizon_days: u32, db: &dyn TaskQuery) -> TaskList;
```

**算法步**

1. `today` = 本地日期（`chrono::Local::now().date_naive()`），**由调用方传入**以便用例构造。
2. `today` 桶：`db.due_on(today)`（`status='pending' AND due_date = today`）。
3. `overdue` 桶：`db.overdue(today)`（`status='pending' AND due_date < today`），按 `due_date` 升序 —— 最该先打的在最前。
4. `upcoming` 桶：`today < due_date <= today + horizon_days`，按 `due_date` 升序；`horizon_days` 默认 7（配置项）。
5. 三个桶各自按 `due_date, template_name, node_seq` 稳定排序。
6. **三个桶互不相交**：`=` / `<` / `>` 三段划分覆盖全部 pending 任务，交集必然为空。
7. `queue`（回访队列）= 全部 `status='pending'` 按 `due_date` 升序 —— 登记时填的「下次回访时间」落在这里（可能远于 `horizon_days`）。队列与三桶同源（同一 pending 集合），只是不限窗口。

**为什么不让界面自己过滤**：清单是「我到底漏了谁」的唯一答案。若界面用三个独立查询去拼，
边界上的任务（`due_date = today` 但已过当天时刻）就可能同时出现在两侧或被漏掉。
三桶由一次分区产生，界面只负责渲染。

**界面呈现（FR-007）**

- 列表 = `queue`（全部 pending 按 `due_date` 升序）一条连续时间线：逾期在上、今日居中、未来在下。
- 滚动容器 `scroll-snap-type: y mandatory`，每条 `scroll-snap-align: center`（老虎机式吸附，一次停一条）。
- 打开页面 / 数据刷新后，把第一条今日任务（无今日任务时取「今天」分隔线）`scrollIntoView({block: 'center'})`。
- 「今天」分隔线的文字带**今日待回访数量**：`今天 · N 待回访 · YYYY-MM-DD`（N = `due_date == today` 的 pending 任务数；N=0 时写 `今天 · 0 待回访 · YYYY-MM-DD`）。
- 右侧悬浮按钮「回到今日」：点击后平滑滚回同一位置。
- 点一行打开**一个合并弹窗**（`Modal.vue` 遮罩 + 对话框）：标题 = 该行（患者姓名 · 病人号）；
  左栏 = 病历（`PatientTimeline`，FR-012），右栏 = 回访登记表单，两栏之间一条竖线（`.modal-split`）。
  **弹窗加宽且两栏不对称**：宽 `min(1180px, 100%)`，右栏（登记）比左栏宽（`1fr : 1.5fr`），右栏的「回访反馈」多行框加高到 `min-height: 132px`（约 5 行）。
  关闭弹窗不重置列表滚动位置。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-01-1**：三个桶两两交集为空，且并集等于该库全部 `pending` 任务。
- **NEG-SLICE-FOLLOW-01-1**：把 `overdue` 的条件从 `<` 改成 `<=` 后，`due_date = today` 的任务必须同时出现在 `today` 与 `overdue`，交集断言报红。
- **INV-SLICE-FOLLOW-01-2**：`days_overdue` 在 `today` 桶恒为 0，在 `overdue` 桶恒为正，在 `upcoming` 桶恒为负。
- **NEG-SLICE-FOLLOW-01-2**：把 `days_overdue` 实现成 `today - base_date` 后，逾期 10 天的任务将报成「10 天前就诊」而不是「逾期 10 天」，断言报红。
- **INV-SLICE-FOLLOW-01-4**：界面时间线取 `queue` 原样渲染（不再按桶重排）；`today ∪ overdue ∪ upcoming ⊆ queue`，且 `queue` 含 7 天以外的未来任务。
- **NEG-SLICE-FOLLOW-01-4**：若界面用 `today + overdue + upcoming` 拼时间线，7 天以外的未来任务会从列表消失，断言报红。
- **INV-SLICE-FOLLOW-01-3**：`queue` 的长度等于该库全部 pending 任务数，且按 `due_date` 升序；`today ∪ overdue ∪ upcoming` 是 `queue` 的子集。
- **NEG-SLICE-FOLLOW-01-3**：把 `queue` 实现成只取 `horizon_days` 内后，30 天后到期的任务不在队列里，断言报红。
- **RED**：`cargo test --test follow_list` 的 `buckets_are_disjoint_and_total` 先红。
- **边界**：库里没有 pending 任务（三桶全空，界面显示「今日无待访」而不是报错）；`horizon_days = 0`（`upcoming` 为空）；跨年边界。

### 9.2 SLICE-FOLLOW-02 — 到期提醒 {#slice-follow-02}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/reminder.rs`）

```rust
pub struct ReminderState {
    pub date: NaiveDate,            // 本地日期
    pub dismissed_at: Option<DateTime<Utc>>,
    pub snoozed_until: Option<DateTime<Utc>>,
}

pub enum ReminderAction { DismissToday, Snooze(Duration), None }

pub struct Badge { pub today: usize, pub overdue: usize }
impl Badge { pub fn total(&self) -> usize { self.today + self.overdue } }
```

**接口**

```rust
pub fn load_state(today: NaiveDate, store: &dyn ReminderStore) -> Result<ReminderState>;
pub fn apply(action: ReminderAction, now: DateTime<Utc>, today: NaiveDate,
             store: &dyn ReminderStore) -> Result<ReminderState>;
/// 是否应当弹汇总。**只读**，绝不改任务。
pub fn should_popup(state: &ReminderState, now: DateTime<Utc>, badge: &Badge) -> bool;
pub fn badge(today: NaiveDate, q: &dyn TaskQuery) -> Badge;
```

**算法步 — `apply`**

1. `DismissToday` → `upsert local_reminder_state(date = today, dismissed_at = now, snoozed_until = NULL)`。
2. `Snooze(d)` → `upsert(..., snoozed_until = now + d)`；`d` 只允许 10 分钟 / 1 小时 / 明天（三档，白名单校验）。
3. `None` → 不写。
4. **`apply` 永不触碰 `task` 表**：它的 repository 只有 `local_reminder_state` 的写权限（构造时只注入那一个 repository）。

**算法步 — `should_popup`**

1. `badge.total() == 0` → `false`（无事可提，不打扰）。
2. `state.date == today && state.dismissed_at.is_some()` → `false`（今天已静音，**重启后依然生效**，因为它是从库读出来的）。
3. `state.snoozed_until > now` → `false`（稍后窗口内）。
4. 否则 `true`。

**算法步 — 跨天检测**

1. 应用内每 60 秒 tick 一次：`Local::now().date_naive()`。
2. 与内存中上一次的日期不同 → 重算 `badge`、更新托盘角标、并且**不自动弹窗**（跨天时医生多半不在电脑前；下一次启动或首次查看清单时再判定）。

**托盘与最小化**：`TrayIconBuilder` 常驻；窗口 `CloseRequested` 拦截为「隐藏到托盘」而非退出；`Quit` 只在托盘菜单里提供。系统通知是**可选增强**：`NotificationExt` 失败只记日志，不影响 `should_popup` 的应用内弹窗。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-02-1**：`DismissToday` 之后重启应用（重新 `load_state`），`should_popup` 仍为 `false`，且 `badge` 数字不变。
- **NEG-SLICE-FOLLOW-02-1**：把静音实现成内存里的 `static mut bool` 后，重启后 `should_popup` 必须变回 `true`，断言报红 —— 这正是 FR-008 第三条判据。
- **INV-SLICE-FOLLOW-02-2**：`Snooze(1h)` 后 `now + 59min` 时 `should_popup == false`，`now + 61min` 时 `== true`。
- **NEG-SLICE-FOLLOW-02-2**：把 `snoozed_until` 比较写成 `>= now` 之外的方向（例如 `<=`）后，窗口内的断言必须报红。
- **INV-SLICE-FOLLOW-02-3**：`apply` 的任何分支都不改变 `task` 表 —— 静音前后对 `task` 全表做字节快照比对，必须完全相同。
- **NEG-SLICE-FOLLOW-02-3**：把 `DismissToday` 实现成顺带 `UPDATE task SET status='skipped'` 后，快照比对必须报红（「静音一次 = 漏一个患者」）。
- **INV-SLICE-FOLLOW-02-4**：断网且系统通知权限关闭时，`should_popup` 与 `badge` 仍能工作（二者只依赖本地库）。
- **NEG-SLICE-FOLLOW-02-4**：把 `badge` 改成依赖系统通知的回执数后，断网场景必须得到 `Badge{0,0}`，断言报红。
- **RED**：`cargo test --test follow_reminder` 的 `dismiss_survives_restart` 先红。
- **边界**：`badge` 为 0 时不弹；同一天先稍后 1 小时再静音（以最后一次为准）；跨天后上一天的 `dismissed_at` 不得延续到新日期。

### 9.3 SLICE-FOLLOW-03 — 回访登记表单 {#slice-follow-03}

#### Implementation Spec

**数据结构**

```rust
pub enum ConnectStatus { Connected, Unreachable, WrongNumber, Refused }

pub struct RecordDraft {
    pub task_uuid: Uuid,
    pub contact_date: NaiveDate,     // 回访时间；默认今天，可改
    pub feedback: String,            // 回访反馈（主字段，自由文本，对应真表那一列）
    // ---- 以下为可选结构化标签 ----
    pub channel: Channel,            // Phone / Sms / WeChat / Visit；默认 Phone
    pub connect_status: ConnectStatus, // 默认 Connected（必选，重拨分支依赖它）
    // 以下仅在 Connected 时可编辑、可提交
    pub symptom: Option<String>,
    pub adherence: Option<Adherence>,
    pub need_revisit: Option<bool>,
    pub script: Option<String>,
    /// 下次回访时间（医生显式填）。两种填法最终都归一到这个日期：
    /// 日历选日期，或 数字+单位（天/周/月）按「回访时间 + N」算出。
    /// `None` = 按 FR-010 规则推算。
    pub next_visit: Option<NaiveDate>,
}
```

**接口**

```rust
/// 表单的可编辑性规则：唯一实现点。
pub fn editable_fields(status: ConnectStatus) -> &'static [Field];
pub fn validate(draft: &RecordDraft) -> Result<(), RecordError>;
```

**算法步**

1. **必填只有两格**：`contact_date`（回访时间）+ `feedback`（回访反馈）—— 与真表一致的最低成本。
   `connect_status` 默认 `Connected`、`channel` 默认 `Phone`，不改也能保存。
2. `connect_status != Connected` → `editable_fields` 返回**空集**；界面据此置灰临床字段。
   `validate` 对「非 Connected 却填了临床字段」的草稿返回 `RecordError::ClinicalFieldsNotApplicable`
   —— 不是静默丢弃，否则会出现「未接通但记录了症状」的脏数据。
3. `Connected` → `feedback` 必填（医生至少写一句回访情况）；`symptom / adherence / need_revisit`
   是**可选标签**，不填不影响保存。
4. `contact_date` 不得晚于今天（不能登记未来的回访）；早于 `task.due_date` 允许（提前回访）。
5. 接通状态是**枚举不是文本**：失访率、重拨、拒访三类统计都从它派生。自由文本会让统计退化成关键词匹配。
6. `next_visit`（下次回访时间）：填了就优先于 FR-010 推算，成为下一任务的 `due_date`；
   `next_visit < contact_date` 拒绝（不能把下次回访排到本次回访之前）。
   两种填法（日历 / 数字+单位）在界面层归一到同一个日期，后端只认日期。

**呈现**：在待回访列表里，登记表单是**合并弹窗的右栏**（左栏是病历，竖线隔开，标题=该行）；
弹窗内字段与上面一致，保存成功后关闭弹窗、列表滚动位置不变。**右栏不再重复报告信息**（报告时间 / 病人号 / 门诊号 / 电话号码 / 报告结论已在左栏的患者信息模块里），右栏只放登记表单本身。右栏比左栏宽（`1fr : 1.5fr`），
「回访反馈」多行框 `min-height: 132px` —— 它是主字段，医生要写一整句话。

**为什么 `script`（话术）跟着记录存**：同一患者下次回访时医生要看得见上次说了什么；
话术内容属实施期可补项（spec#open-questions 第 3 条），V0 允许为空。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-03-1**：`connect_status != Connected` 时 `editable_fields` 为空集，且 `validate` 拒绝任何非空临床字段。
- **NEG-SLICE-FOLLOW-03-1**：把 `editable_fields` 改成对任何状态都返回全集后，未接通草稿带症状必须通过校验，断言报红。
- **INV-SLICE-FOLLOW-03-2**：`Connected` 且 `feedback` 为空时 `validate` 返回 `ConclusionRequired`。
- **NEG-SLICE-FOLLOW-03-2**：把 `feedback` 改成可空后，空反馈草稿必须通过，断言报红。
- **INV-SLICE-FOLLOW-03-5**：`next_visit` 早于 `contact_date` 时 `validate` 返回 `NextVisitBeforeContact`。
- **NEG-SLICE-FOLLOW-03-5**：允许 `next_visit < contact_date` 后，一个「明天回访、下次回访昨天」的草稿会入库，断言报红。
- **INV-SLICE-FOLLOW-03-4**：只填 `contact_date` + `feedback`（其余标签留空）的草稿必须保存成功（FR-009 判据）。
- **NEG-SLICE-FOLLOW-03-4**：把任一可选标签改成必填后，两格草稿被拒，断言报红 —— 否则真表那两格填不满就存不了。
- **INV-SLICE-FOLLOW-03-3**：`contact_date > today` 一律拒绝。
- **NEG-SLICE-FOLLOW-03-3**：允许未来日期后，一条 3 天后的登记必须入库并让「本月已访」统计提前膨胀，断言报红。
- **RED**：`cargo test --test follow_form` 的 `non_connected_disables_clinical_fields` 先红。
- **边界**：`contact_date` 早于 `due_date` 很多（提前回访）；`channel` 为 `Visit`（患者直接来诊）；同一天二次登记同一任务（第二次应被 `record.task_uuid` 唯一约束拒绝）。

### 9.4 SLICE-FOLLOW-04 — 登记保存的单事务编排 {#slice-follow-04}

#### Implementation Spec

**接口**

```rust
pub fn save(draft: &RecordDraft, deps: &Deps) -> Result<SaveOutcome, FollowupError>;

pub struct Deps<'a> {
    pub store: &'a dyn TxStore,      // M-STORE 的 register_followup
    pub schedule: &'a ScheduleApi,   // M-SCHEDULE 的 next_task / redial / closeout
}

pub struct SaveOutcome { pub record_uuid: Uuid, pub next: Option<NextTaskInfo> }
```

**算法步**

1. `validate(draft)`；失败直接返回，不进事务。
2. 读原 task 的 `TaskFacts`（`base_date / offset_days / base_mode / due_date`）。
3. **按 `connect_status` 分派**（这是 §9.5 的调用约定，此处落地）：
   - `Connected` 且用户选择「结束随访」→ `schedule.closeout()` → `next = None`
   - `Connected` 且填了 `next_visit` → **用该日期**：`due_date = next_visit`，
     `offset_days = next_visit − 基准日`（保住 `base_date + offset_days = due_date`）；
     若下一节点任务已存在（FR-004 预生成）→ **改期**它（追加 `task_reschedule`，原因「医生指定下次回访」），
     不新建；否则新建一条 `origin = "manual-next"` 的任务
   - `Connected` → `schedule.next_task(NextRequest{ base_mode, ... })` → `Some`
   - 其余三种 → `schedule.redial(contact_date)` → `Some`
4. 调 `store.register_followup(req, next_task)` —— **整个写库是一次调用、一个事务**。
5. 返回 `SaveOutcome`，界面据此显示「下次回访：YYYY-MM-DD（推导说明）」。

**为什么编排在这一层而不是 repository**：选哪个分支是**业务判断**（M-FOLLOWUP），
而「三步要么全成」是**存储保证**（M-STORE）。把二者混在一起，要么领域层拿到数据库连接
（越界，破坏 NFR-004），要么事务被拆散（丢掉原子性）。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-04-4**：填了 `next_visit = D` 保存后，下一任务的 `due_date == D`，且 `base_date + offset_days == D`；该任务出现在回访队列里。
- **NEG-SLICE-FOLLOW-04-4**：忽略 `next_visit` 改用模板间隔后，`due_date` 不等于 D，断言报红。
- **INV-SLICE-FOLLOW-04-5**：下一节点任务已存在时，填 `next_visit = D` 只改期它（任务数不变、`task_reschedule` +1），不新建第二条。
- **NEG-SLICE-FOLLOW-04-5**：把「改期」实现成「再建一条」后，同一 `(visit, template, node_seq)` 撞唯一索引，断言报红。
- **INV-SLICE-FOLLOW-04-1**：一次成功保存后，`record` +1、原 task 为 `done`、`next_task_uuid` 指向新任务、新任务 `due_date` 等于 `SaveOutcome.next` 里的值。
- **NEG-SLICE-FOLLOW-04-1**：把 `next_task` 的 `due_date` 与 `SaveOutcome.next` 分别计算一次（不共用同一对象）后，两者可能不一致 —— assert 相等必须报红。
- **INV-SLICE-FOLLOW-04-2**：`register_followup` 失败时，`SaveOutcome` 不返回，库中无任何变化。
- **NEG-SLICE-FOLLOW-04-2**：把三步改成三个独立调用后注入失败，必须留下「有 record 无新任务」，断言报红。
- **INV-SLICE-FOLLOW-04-3**：非 `Connected` 的保存，`SaveOutcome` 里临床字段一律为 `None`。
- **NEG-SLICE-FOLLOW-04-3**：把临床字段原样透传后，未接通记录会带症状，断言报红。
- **RED**：`cargo test --test follow_save` 的 `save_is_single_transaction` 先红。
- **边界**：保存时原 task 已被另一窗口标为 `done`（返回 `TaskNotPending`）；`base_mode` 单任务覆盖配置；`contact_date` 跨月。

### 9.5 SLICE-FOLLOW-05 — 反例路径 {#slice-follow-05}

#### Implementation Spec

**三条反例路径的判定表**（唯一实现点，`fn route(status) -> Branch`）

| `connect_status` | 分支 | 下一任务 | 临床字段 |
|:--|:--|:--|:--|
| `Connected` + 结束随访 | `End` | 无 | 记录 |
| `Connected` | `Next` | `base_mode` 推算 | 记录 |
| `Unreachable` | `Redial` | 次日 | 空 |
| `WrongNumber` | `Redial` | 次日 | 空 |
| `Refused` | `Redial` | 次日 | 空（拒访本身记在 `connect_status`） |

**算法步**

1. `route` 是纯函数，只有这一处 switch。UI、保存、统计都调它，不允许各自判断。
2. `Redial` 一律 `offset_days = 1`，不查模板间隔 —— 未接通与模板节奏无关。
3. `End` 之后该链 `pending` 任务为 0；后续对同一链的登记请求由 M-STORE 返回 `TaskNotPending`。
4. `Refused` 也走 `Redial` 而不是 `End`：医生可能过几天再劝一次；真正「不再随访」由医生显式选 `End`。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-05-1**：三种非接通状态的下一任务 `due_date` 恒等于 `contact_date + 1`。
- **NEG-SLICE-FOLLOW-05-1**：把 `Redial` 改成用模板间隔后，未接通用例的日期必须偏离次日，断言报红。
- **INV-SLICE-FOLLOW-05-2**：`End` 之后该链的 `pending` 任务数为 0，且再次登记被拒（`TaskNotPending`）。
- **NEG-SLICE-FOLLOW-05-2**：把 `End` 实现成「只把当前任务标 done、不抑制后继」后，会多出一条 pending，断言报红。
- **INV-SLICE-FOLLOW-05-3**：`route` 是全项目唯一的接通状态分派点（静态断言：`match connect_status` 只出现在 `route` 与 `editable_fields` 两处）。
- **NEG-SLICE-FOLLOW-05-3**：在 UI 层再写一个 `if status == Unreachable` 后，静态检查必须报红 —— 分散判断会让三条路径逐渐不一致。
- **INV-SLICE-FOLLOW-05-4**：`Refused` 仍产生次日任务（不静默终止随访）。
- **NEG-SLICE-FOLLOW-05-4**：把 `Refused` 并入 `End` 后，拒访一次即从清单消失，断言报红 —— 那等于悄悄丢掉一个患者。
- **RED**：`cargo test --test follow_branches` 的 `refused_still_redials` 先红。
- **边界**：连续三次未接通（三次 redial，第三次仍是次日）；`WrongNumber` 后医生改号再访（正常 `Connected`）；`End` 后同一患者新就诊（新 visit → 新链，可继续随访）。

### 9.6 SLICE-FOLLOW-06 — 患者时间线 {#slice-follow-06}

#### Implementation Spec

**数据结构**

```rust
pub struct TimelineEntry {
    pub at: NaiveDate,
    pub kind: EntryKind,              // Visit / Record / TaskDue / Reschedule
    pub visit_uuid: Uuid,             // 归属哪条就诊链
    pub chain_label: String,          // 「2026-01-05 首次就诊」/「2026-06-02 复诊」
    pub summary: String,
    pub task_uuid: Option<Uuid>,
}

pub fn timeline(patient: Uuid, q: &dyn TimelineQuery) -> Vec<TimelineEntry>;
```

**算法步**

1. 取该患者全部 `visit`（含作废的，标灰），按 `visit_date` 升序编号，生成 `chain_label`。
2. 对每条 visit 取其下 task 与 record。
3. 合并为一条按 `at` 降序的流（最近的在最上）。
4. **按链分组呈现**：同一 `visit_uuid` 的条目在视觉上归到同一 `chain_label` 下，但时间顺序仍是全局的 —— 医生既要看「这次就诊后发生了什么」，也要看「最近的总体情况」。
5. 作废 visit 的条目保留但标记「已作废」，其 task 若被取消也一并显示原因。

**呈现**：病历以弹窗打开（`Modal.vue`）—— 在待回访列表里是**合并弹窗的左栏**（右栏是登记表单，竖线隔开，标题=该行）；在检索患者里是独立的病历弹窗；都不内联在页面里。**左栏小标题只写「病历」，不再重复患者姓名**（弹窗标题已含），检索弹窗里仍写「{姓名} 的病历」。

**患者信息模块**（病历上方，FR-012）：五列 —— `patient_no` 病人号、`outpatient_no` 门诊号、
`phone` 电话号码、`report_date` 报告时间、`report_conclusion` 报告结论。数据来自 `TimelineDto.patient_info`
（最近一次就诊的那份报告）；在待回访列表的合并弹窗里用该行任务卡上的同一组字段（那一行对应的那份报告）。

```rust
pub struct PatientInfoDto {
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub phone: Option<String>,
    pub report_date: Option<String>,
    pub report_conclusion: Option<String>,
}
// TimelineDto 增 patient_info: PatientInfoDto
```

**为什么不能把 visit 与 task 合成一条查询**：一个患者两次就诊是两条**互不影响**的链
（FR-002）。用 `JOIN` 拍平后，第二次就诊的记录会挂到第一次的链上，医生看到的病历顺序是错的。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-06-1**：一个患者两次就诊两条链时，时间线出现两个不同的 `chain_label`，且每条记录的 `visit_uuid` 归属正确。
- **NEG-SLICE-FOLLOW-06-1**：把查询拍平成「patient → record」两表 JOIN 后，第二次就诊的记录必须错挂到第一条链，断言报红。
- **INV-SLICE-FOLLOW-06-2**：时间线按 `at` 降序，且同一 `at` 的条目顺序稳定（按 `visit_uuid` 再按 `kind`）。
- **NEG-SLICE-FOLLOW-06-2**：去掉稳定排序键后，同一日期的多条记录顺序在两次调用间可能不同，断言报红。
- **INV-SLICE-FOLLOW-06-3**：作废 visit 的条目仍在时间线里可见（不得消失）。
- **NEG-SLICE-FOLLOW-06-3**：把软删过滤套到 visit 上后，作废就诊的记录会整体消失，断言报红 —— 病历不能因为「作废」而断档。
- **RED**：`cargo test --test follow_timeline` 的 `two_chains_stay_separate` 先红。
- **边界**：只有一次就诊（单链）；只有 visit 没有 task（刚导入未生成）；作废 visit 但其 task 仍 pending（应显示「已取消」原因）；同一患者 10 次就诊。

### 9.7 SLICE-FOLLOW-07 — 回访时间填写组件与平台录入 {#slice-follow-07}

#### Implementation Spec

**组件接口**（`src/components/VisitTimePicker.vue`）

```ts
props: {
  open: boolean;
  title: string;              // 弹窗标题（如「录入回访时间 · 张三」）
  baseDate: string;           // YYYY-MM-DD 基准日：数字+单位 的起点；早于它的日期不可选
  modelValue: string | null;  // 当前值（YYYY-MM-DD）；null = 未设置
  busy?: boolean;
  error?: string;
}
emits: { close: []; confirm: [date: string] }
```

**组件算法步**

1. `UNIT_DAYS = { day: 1, week: 7, month: 30 }` —— 与 `M-SCHEDULE` 的 `Interval::to_days` 同系数（月 = 30 天，不按自然月）。
2. 打开时：`selected = modelValue`；`viewMonth` = `selected` 或 `baseDate` 所在月；`num / unit` 由
   `delta(baseDate, selected)` 反推（`fromDelta`）。
3. **点日历某天 `d`**（`d >= baseDate`）：`selected = d`；`num / unit = fromDelta(delta(baseDate, d))`。
   `fromDelta(0) = (0, day)`；`delta % 30 == 0 → (delta / 30, month)`；`delta % 7 == 0 → (delta / 7, week)`；
   否则 `(delta, day)`。
4. **改数字或单位**：`n = Number(num)` 必须是非负整数；`selected = addDays(baseDate, n * UNIT_DAYS[unit])`；
   `viewMonth = selected` 所在月（日历跟着定位并高亮）。
5. 早于 `baseDate` 的日期在日历上禁用；`selected == null` 或 `< baseDate` 时「确定」禁用。
6. 确定 → `emit('confirm', selected)`。组件**不写库、不发请求**：写入由消费方决定。
7. 日期加减用 UTC（`Date.UTC(y, m - 1, d + n)`），避免本地时区把日期挪一天。

**回访录入页接入**（`src/views/TaskListView.vue`）

- 「下次回访时间」区：按钮「选择下次回访时间…」/「修改…」+ 当前值回显 + 「清除」；
  `baseDate = form.contactDate`，`modelValue = form.nextVisitDate || null`。
- `nextVisitResolved = (!isConnected || endAfterVisit) ? null : (form.nextVisitDate || null)`。
- 删除原 `nextVisitMode / nextVisitNum / nextVisitUnit` 与内联日期 / 数字输入；`nextVisit` 仍只发一个日期。

**检索页录入**（`src/views/SearchView.vue` + `commands::set_next_visit`）

- 名单操作列：`<button class="btn btn--ghost" @click.stop="openPicker(r)">录入回访时间</button>`，
  放在「病历 →」**之前**（`@click.stop` 不触发行点击打开病历）。
- 弹窗：`VisitTimePicker`，`baseDate = todayIso()`，`modelValue = row.next_due_date`。
- 保存 → `api.setNextVisit(patient_uuid, date)` → `commands::set_next_visit`：

```rust
pub struct SetNextVisitInput { pub patient_uuid: String, pub next_visit: String }
pub struct SetNextVisitDto {
    pub task_uuid: String, pub original_due: String, pub due_date: String, pub explain: String,
}
pub fn set_next_visit(db: &Db, input: &SetNextVisitInput, today: Date) -> UcResult<SetNextVisitDto>
```

算法步：

1. `patient_uuid` 解析为 UUID（`bad_uuid`）；`next_visit` 解析为日期（`bad_date`）。
2. `next_visit < today` → `invalid_next_visit`「下次回访时间不能早于今天」。
3. `TaskRepo::earliest_pending_for_patient(patient_uuid)`：
   `status = 'pending' AND t.deleted_at IS NULL AND v.deleted_at IS NULL ORDER BY due_date ASC, node_seq ASC, uuid ASC LIMIT 1`；
   没有 → `no_pending_task`「该患者没有待办任务」。
4. `TaskRepo::reschedule(task.uuid, date, Some("平台录入回访时间"))` —— 重设 `base_date = date − offset_days`、
   写 `due_date = date`、追加一条 `task_reschedule`（复用既有实现，不另写 SQL）。
5. 返回 `{ task_uuid, original_due, due_date, explain }`。

**检索行 DTO**：`SearchRowDto.next_due_date: Option<String>` = 该患者最早一条 pending 任务的 `due_date`
（`domain/query.rs` 的 `search` 用 `MIN(due_date)` 子查询；无 pending → null）。弹窗用它回显当前值。

**CLI**（`src-tauri/src/bin/folu.rs`）：`set-next-visit --patient <uuid> --date YYYY-MM-DD`；
`search --name <片段>` 输出每行含 `next_due_date`（供 harness 驱动真实二进制）。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-07-1**：`set_next_visit` 后，最早待办任务 `due_date == D` 且 `base_date + offset_days == D`（架构不变量 1），
  `task_reschedule` +1，任务总数不变，其余任务不动。
- **NEG-SLICE-FOLLOW-07-1**：把实现改成只 `UPDATE task SET due_date = D`（不重设 `base_date`）后，`verify` 的等式校验必须报红。
- **INV-SLICE-FOLLOW-07-2**：多条 pending 时改的是 `due_date` 最小的那条；同一天时取 `node_seq` 最小的。
- **NEG-SLICE-FOLLOW-07-2**：改成取 `MAX(due_date)` 或 `node_seq` 最大后，断言报红。
- **INV-SLICE-FOLLOW-07-3**：`next_visit < today` 被拒且库不变；没有 pending 任务的患者被拒且库不变。
- **NEG-SLICE-FOLLOW-07-3**：去掉日期下限检查后，一条昨天的日期会写入并让任务立刻逾期，断言报红。
- **INV-SLICE-FOLLOW-07-4**：`search` 返回的 `next_due_date` 等于该患者最早 pending 任务的 `due_date`；改期后随之变化。
- **NEG-SLICE-FOLLOW-07-4**：把子查询改成 `MAX(due_date)` 后，3 节点模板的患者 `next_due_date` 将等于第 3 节点日期，断言报红。
- **INV-SLICE-FOLLOW-07-5**：组件两种输入的换算一致：`3 周` 与 `21 天`、`3 月` 与 `90 天` 得到同一日期；日历点选后回填的数字+单位重算回同一日。
- **NEG-SLICE-FOLLOW-07-5**：把月折算改成 31 天后，「3 月」与「90 天」不再相等，断言报红。
- **RED**：`cargo test --test follow_next_visit` 的 `set_next_visit_reschedules_earliest_task` 先红。
- **边界**：日期 = 今天（允许，0 天）；患者有 pending 但 visit 已作废（不算）；同一患者两条就诊链各有 pending（取全局最早）；
  `num = 0`（= 基准日当天）；`selected` 为空时「确定」禁用。

### 9.8 SLICE-FOLLOW-08 — 回访登记新增 Hp 检测与病检两项 {#slice-follow-08}

#### Implementation Spec

**需求与取舍**（见 `V0-DESIGN-FOLLOWUP-001#hp-biopsy`）：在 FR-009 回访登记表单上**新增**两项结构化录入，
保留原有「症状」与「用药依从」——

1. **是否查 Hp**：单选 是 / 否；选「是」后单选 阳性 / 阴性（必选）。
2. **是否病检**：单选 是 / 否；选「是」后填写框填病检结果（必填）。

表单位于右栏「回访反馈」多行框之后、「症状 / 用药依从」两格之前；右栏内容自然增高，不压缩既有控件。

**数据结构**（`src-tauri/src/store/record.rs`）

```rust
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum HpResult { Positive, Negative }
impl HpResult {
    pub fn as_str(self) -> &'static str { /* "positive" | "negative" */ }
    pub fn parse(s: &str) -> Option<HpResult> { /* 未知串返回 None */ }
}

pub struct RegisterRequest {
    // …既有字段不变…
    pub hp_tested: Option<bool>,        // NULL / 1 是 / 0 否
    pub hp_result: Option<HpResult>,    // 仅 hp_tested=Some(true) 时非空
    pub biopsy_done: Option<bool>,      // NULL / 1 是 / 0 否
    pub biopsy_result: Option<String>,  // 仅 biopsy_done=Some(true) 时非空
}
```

`domain/followup.rs` 的 `RecordDraft` 增加同名四字段；`Field` 枚举追加
`HpTested / HpResult / BiopsyDone / BiopsyResult`（`editable_fields` 的 `ALL` 由 4 项变 8 项，`NONE` 不变）。

**schema v3 迁移**（`src-tauri/src/store/schema.rs`）

- `SCHEMA_VERSION = 3`；`MIGRATION_0003` 全新追加，**不改** `MIGRATION_0001` / `MIGRATION_0002`：

```sql
ALTER TABLE record ADD COLUMN hp_tested INTEGER;
ALTER TABLE record ADD COLUMN hp_result TEXT;
ALTER TABLE record ADD COLUMN biopsy_done INTEGER;
ALTER TABLE record ADD COLUMN biopsy_result TEXT;
```

- `MIGRATIONS = &[(1, MIGRATION_0001), (2, MIGRATION_0002), (3, MIGRATION_0003)]`。
- 旧记录（v2 及更早）四列为 NULL，表示「未填」。

**校验**（`src-tauri/src/domain/followup.rs::validate`）

1. 既有规则全部不变：`contact_date > today` 拒绝；`next_visit < contact_date` 拒绝；`connect_status != Connected` 时任何临床字段非空 → `ClinicalFieldsNotApplicable`。
2. 非接通的「临床字段」集合扩到 8 个：`symptom / adherence / need_revisit / feedback / hp_tested / hp_result / biopsy_done / biopsy_result`；任一非空即 `ClinicalFieldsNotApplicable`。
3. 接通时追加四条判据（错误变体 `DraftError` 新增四项）：
   - `hp_tested == Some(true)` 且 `hp_result.is_none()` → `HpResultRequired`；
   - `hp_result.is_some()` 且 `hp_tested != Some(true)` → `HpResultNotApplicable`；
   - `biopsy_done == Some(true)` 且 `biopsy_result` 去空白后为空 → `BiopsyResultRequired`；
   - `biopsy_result` 去空白后非空且 `biopsy_done != Some(true)` → `BiopsyResultNotApplicable`。
4. 四项全部可选：全空不触发任何新错误，既有「只填回访时间 + 回访反馈」两格保存不受影响。

**存储写入**（`src-tauri/src/store/record.rs::register_followup_action`）

1. 非接通守卫（`ClinicalFieldsNotApplicable`）把 4 个新字段一并纳入：任一 `is_some()` 即拒绝。
2. `INSERT INTO record(...)` 在既有 10 列后追加 `hp_tested, hp_result, biopsy_done, biopsy_result`：
   - `hp_tested` / `biopsy_done`：`Some(true) → 1`、`Some(false) → 0`、`None → NULL`；
   - `hp_result`：`Some(r) → r.as_str()`，`None → NULL`；
   - `biopsy_result`：复用 `opt()`（空串归 NULL），`Some(trim 后非空串)` 落 TEXT。

**用例层**（`src-tauri/src/commands.rs::register_followup`）

- `RegisterInput` 追加 `hp_tested: Option<bool>`、`hp_result: Option<String>`、`biopsy_done: Option<bool>`、`biopsy_result: Option<String>`。
- 解析：`hp_result` 去空白后为空 → `None`；`"positive" → Positive`；`"negative" → Negative`；其它 → `UseCaseError::new("bad_hp_result", …)`。
  `biopsy_result` 去空白后为空 → `None`，否则保留 trim 后文本。
- 组装 `RecordDraft` 调 `validate`；写 `RegisterRequest` 时**仅 `status.is_connected()` 才传四项**，非接通一律 `None`（与 symptom / adherence / need_revisit / feedback 同规则）。
- Tauri 载荷（`src-tauri/src/main.rs::RegisterPayload`，`#[serde(rename_all = "camelCase")]`）追加 `hp_tested` / `hp_result` / `biopsy_done` / `biopsy_result`，原样转发进 `RegisterInput`。
- CLI（`src-tauri/src/bin/folu.rs::register_cmd`）追加：
  `--hp-tested yes|no`、`--hp-result positive|negative`、`--biopsy-done yes|no`、`--biopsy-result <文本>`（未给即 `None`）。

**时间线摘要**（`src-tauri/src/commands.rs::patient_timeline`）

- record 查询列追加 `hp_tested, hp_result, biopsy_done, biopsy_result`。
- 摘要片段追加在 symptom 之后、feedback 之前：
  - `hp_tested = 1` → `查Hp：是（阳性|阴性）`（结果为空则 `查Hp：是`）；`hp_tested = 0` → `查Hp：否`；NULL 不追加。
  - `biopsy_done = 1` → `病检：是（<结果>）`；`biopsy_done = 0` → `病检：否`；NULL 不追加。

**导出**（`src-tauri/src/domain/export.rs`）

- `RECORD_COLUMNS: [&str; 22]`：原有 18 列**顺序与列名逐字不变**，在「需复诊」之后追加
  `"是否查Hp", "Hp结果", "是否病检", "病检结果"`。
- `RecordRow` 追加 `hp_tested / hp_result / biopsy_done / biopsy_result: String`；`cells()` 返回 `[&str; 22]`。
- `fetch_records` 的 SELECT 在 `need_revisit` 之后追加 4 列并映射：
  - `CASE WHEN r.hp_tested IS NULL THEN '' WHEN r.hp_tested=1 THEN '是' ELSE '否' END`
  - `CASE r.hp_result WHEN 'positive' THEN '阳性' WHEN 'negative' THEN '阴性' ELSE '' END`
  - `CASE WHEN r.biopsy_done IS NULL THEN '' WHEN r.biopsy_done=1 THEN '是' ELSE '否' END`
  - `COALESCE(r.biopsy_result,'')`

**前端**（`src/views/TaskListView.vue` + `src/api.ts` + `src/styles.css`）

- `api.ts` 的 `RegisterPayload` 追加：`hpTested: boolean | null`、`hpResult: "positive" | "negative" | null`、
  `biopsyDone: boolean | null`、`biopsyResult: string | null`。
- `form` 追加 `hpTested: "" | "yes" | "no"`、`hpResult: "" | "positive" | "negative"`、
  `biopsyDone: "" | "yes" | "no"`、`biopsyResult: string`；`open()` 时重置为 `""`。
- 模板（右栏，回访反馈 textarea 之后、症状 / 用药依从 `form-grid` 之前）：
  1. 第一行 `form-grid`：「是否查 Hp（可选）」单选 是 / 否；`form.hpTested === 'yes'` 时同一行显示
     「Hp 结果（必选）」单选 阳性 / 阴性。切换「是否查 Hp」时清空 `form.hpResult`。
  2. 第二行 `form-grid`：「是否病检（可选）」单选 是 / 否；`form.biopsyDone === 'yes'` 时同一行显示
     「病检结果」输入框（placeholder「填写病检结果」）。
  3. 所有新控件 `:disabled="clinicalDisabled"`（非接通置灰）。单选样式类 `.radio-row` / `.radio-opt`（新增，不碰既有 `.input` / `.select` 规则）。
  4. **不修改** `.modal-split-right .textarea { min-height: 132px }`、`.modal-split-left { max-height: 70vh }`、
     `.modal { max-height: 88vh; overflow-y: auto }` 与 `.form-grid` 定义：新增两行只增加右栏内容高度。
- `save()` 映射：`"" → null`；`"yes" → true`；`"no" → false`；
  `hpResult` 仅 `hpTested === "yes"` 时发（空串发 null）；
  `biopsyResult` 仅 `biopsyDone === "yes"` 且 `trim()` 非空时发 trim 后的文本，否则 null。

#### Quality-Attribute Handling

- **INV-SLICE-FOLLOW-08-1**：`hp_tested=true` 保存后 `record.hp_tested=1` 且 `hp_result` 等于提交的 `positive|negative`；`hp_tested` 为 `false` 或未填时 `hp_result` 为 NULL。
- **NEG-SLICE-FOLLOW-08-1**：去掉「是 → 必选结果」校验后，`hp_tested=true, hp_result=None` 的草稿入库成功，断言报红。
- **INV-SLICE-FOLLOW-08-2**：`biopsy_done=true` 且结果去空白非空时保存后 `record.biopsy_done=1`、`biopsy_result` 等于 trim 后文本；`biopsy_done` 为 `false` 或未填时 `biopsy_result` 为 NULL。
- **NEG-SLICE-FOLLOW-08-2**：把「是 → 结果必填」改成允许空串后，「是 + 空结果」入库成功，断言报红。
- **INV-SLICE-FOLLOW-08-3**：选「否」或未填却带结果（`hp_tested != Some(true)` 且有 `hp_result`，或 `biopsy_done != Some(true)` 且有非空 `biopsy_result`）被 `validate` 拒绝（`HpResultNotApplicable` / `BiopsyResultNotApplicable`），库计数不变。
- **NEG-SLICE-FOLLOW-08-3**：去掉反向依赖检查后，`hp_tested=false + hp_result=positive` 的脏组合入库成功，断言报红。
- **INV-SLICE-FOLLOW-08-4**：非接通状态下四个新字段任一非空都被拒（`ClinicalFieldsNotApplicable` 或 use-case `invalid_draft`），库不变；`editable_fields` 对非接通返回空集覆盖这四项。
- **NEG-SLICE-FOLLOW-08-4**：把新字段从非接通守卫中排除后，未接通 + `hp_tested=true` 的草稿被保存，断言报红。
- **INV-SLICE-FOLLOW-08-5**：四项全空时「只填回访时间 + 回访反馈」仍保存成功，record 四列均为 NULL（最小两格规则不被破坏）。
- **NEG-SLICE-FOLLOW-08-5**：把任一新增字段改成必填后，两格草稿被拒，断言报红。
- **INV-SLICE-FOLLOW-08-6**：导出表头前 8 列与原 18 列顺序/列名逐字不变，第 19–22 列为 `是否查Hp, Hp结果, 是否病检, 病检结果`；取值映射 `是/否`、`阳性/阴性`、病检结果原文。
- **NEG-SLICE-FOLLOW-08-6**：把新列插到「需复诊」之前（破坏原 18 列顺序）后，表头逐字断言报红。
- **INV-SLICE-FOLLOW-08-7**：v2 库升级到 v3 后 `user_version=3`，既有 record 四列为 NULL 且原有列数据不变；从前一版本起的连续升级路径成立。
- **NEG-SLICE-FOLLOW-08-7**：v3 迁移少写一列（如漏 `biopsy_result`）后，升级后的列存在性断言报红。
- **RED**：`cargo test --test follow_record_fields` 的 `hp_yes_requires_result` 先红。
- **边界**：只填 `hp_tested=false` 不填病检；`biopsy_result` 只有空白；`hp_result` 为未知串被拒；填写新字段不影响下次回访推算与后继任务；
  患者只应看到「是」时才出现的结果控件，切换 是 → 否 清空结果；时间线摘要含新字段片段。

## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| d-2 | 设计把登记表单列为独立组件 `RecordForm.vue`，实现把表单放在 `TaskListView.vue` 内 | design-fix → 已闭合 | 表单只在这个上下文里出现（它的入参就是被选中的那一条任务卡）；拆成子组件要额外透传「选中的卡片 + 刷新回调」，换不来任何复用。设计 delta 已改为两组件：`TaskListView.vue`（清单 + 内联登记）与 `PatientTimeline.vue`（病历流） |
| d-1 | §9.4 的「登记后生成下一周期」与 FR-004 的「一次就诊预生成全部节点任务」在模板有多节点时冲突：登记节点 1 时节点 2 的任务**已经存在**，再生成会撞 `ux_task_business`（同一 visit+template+node_seq） | design-fix → 已闭合 | 补一条判定规则：**下一节点任务已存在时，登记只关当前任务、不新建**（`next_task = None`），并把已存在任务的到期日回显给界面；只有链条要超出模板已有节点时（开放式随访）才真正新建。落点在 `bin/folu.rs::register_cmd` 的 `next_already_exists` 分岔 |
