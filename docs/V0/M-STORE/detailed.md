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
> 本模块是**唯一**允许出现 SQL 字面量的模块（NFR-004）。领域层只调用这里的方法签名。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|
| <code>SLICE-STORE-01</code> | §9.1 | schema 与迁移骨架：八表 DDL、迁移版本表、六业务表公共字段 |
| <code>SLICE-STORE-02</code> | §9.2 | patient / visit repository：唯一键、软删过滤、visit 作废级联 |
| <code>SLICE-STORE-03</code> | §9.3 | template / template_node / task 三个 repository |
| <code>SLICE-STORE-04</code> | §9.4 | record repository 与事务原语 |
| <code>SLICE-STORE-05</code> | §9.5 | 数据保全：快照加密、库文件位置、清空全部数据 |

### 9.1 SLICE-STORE-01 — schema 与迁移骨架 {#slice-store-01}

#### Implementation Spec

**数据结构**（`src-tauri/src/store/schema.rs`）

```rust
/// 当前 schema 版本。任何 DDL 变更都必须 +1 并追加一条迁移。
pub const SCHEMA_VERSION: i32 = 2;

/// (version, sql)。按 version 升序执行；version 必须从 1 连续到 SCHEMA_VERSION。
pub const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_real_sheet.sql")),
];
```

`migrations/0002_real_sheet.sql` 对齐医生真实在用的**回访登记表**
（`患者姓名|报告时间|病人号|门诊号|电话号码|回访时间|回访反馈|报告结论`）。
**只加列、不动旧列**：就诊日期、模板、任务、到期日全部保留 —— 那张表只覆盖「登记回访」这一件事。

```sql
ALTER TABLE patient ADD COLUMN patient_no TEXT;
CREATE UNIQUE INDEX ux_patient_no ON patient(patient_no)
  WHERE patient_no IS NOT NULL AND deleted_at IS NULL;

ALTER TABLE visit ADD COLUMN outpatient_no TEXT;
ALTER TABLE visit ADD COLUMN report_date TEXT;
ALTER TABLE visit ADD COLUMN report_conclusion TEXT;
CREATE UNIQUE INDEX ux_visit_outpatient_no ON visit(outpatient_no)
  WHERE outpatient_no IS NOT NULL AND deleted_at IS NULL;

ALTER TABLE record RENAME COLUMN conclusion TO feedback;
```

`migrations/0001_init.sql` 建八张表。所有业务表带 `uuid TEXT PRIMARY KEY` /
`updated_at TEXT NOT NULL` / `deleted_at TEXT`（NFR-003）：

```sql
PRAGMA foreign_keys = ON;

CREATE TABLE patient (
  uuid       TEXT PRIMARY KEY,
  patient_no TEXT,                      -- v2：病人号（HIS 主索引），第一身份键
  name       TEXT NOT NULL,
  gender     TEXT NOT NULL CHECK (gender IN ('男','女','未知')),
  birth_date TEXT,                      -- ISO-8601，可空
  phone      TEXT,                      -- 归一后 11 位，可空
  medical_no TEXT,
  note       TEXT,
  updated_at TEXT NOT NULL,
  deleted_at TEXT
);
CREATE UNIQUE INDEX ux_patient_phone ON patient(phone)
  WHERE phone IS NOT NULL AND deleted_at IS NULL;
CREATE UNIQUE INDEX ux_patient_name_birth ON patient(name, birth_date)
  WHERE phone IS NULL AND birth_date IS NOT NULL AND deleted_at IS NULL;
CREATE UNIQUE INDEX ux_patient_no ON patient(patient_no)
  WHERE patient_no IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE visit (
  uuid            TEXT PRIMARY KEY,
  patient_uuid    TEXT NOT NULL REFERENCES patient(uuid),
  visit_date      TEXT NOT NULL,
  visit_type      TEXT NOT NULL,
  seq_no          INTEGER NOT NULL DEFAULT 1,   -- 同类型同日第几次就诊
  outpatient_no   TEXT,                  -- v2：门诊号（如 D1712842）
  report_date     TEXT,                  -- v2：报告时间（独立于就诊日期）
  report_conclusion TEXT,                -- v2：报告结论（自由文本，可含多个诊断项）
  chief_complaint TEXT, diagnosis TEXT, endoscopy TEXT, pathology TEXT,
  hp_status       TEXT, treatment TEXT, memo TEXT,
  updated_at      TEXT NOT NULL, deleted_at TEXT
);
-- 数据库能表达「同类型同日真的来了两次」；导入的幂等键另算（见 V0-DETAIL-IMPORT-001 §9.4）
CREATE UNIQUE INDEX ux_visit_business
  ON visit(patient_uuid, visit_date, visit_type, seq_no) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX ux_visit_outpatient_no ON visit(outpatient_no)
  WHERE outpatient_no IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE template (
  uuid TEXT PRIMARY KEY, name TEXT NOT NULL, basis TEXT,
  is_active INTEGER NOT NULL DEFAULT 1,
  updated_at TEXT NOT NULL, deleted_at TEXT
);
CREATE UNIQUE INDEX ux_template_name ON template(name) WHERE deleted_at IS NULL;

CREATE TABLE template_node (
  uuid         TEXT PRIMARY KEY,
  template_uuid TEXT NOT NULL REFERENCES template(uuid),
  seq          INTEGER NOT NULL,
  offset_days  INTEGER NOT NULL CHECK (offset_days >= 0),
  task_kind    TEXT NOT NULL,
  script       TEXT,
  updated_at   TEXT NOT NULL, deleted_at TEXT
);
CREATE UNIQUE INDEX ux_template_node_seq ON template_node(template_uuid, seq)
  WHERE deleted_at IS NULL;

CREATE TABLE task (
  uuid          TEXT PRIMARY KEY,
  visit_uuid    TEXT NOT NULL REFERENCES visit(uuid),
  template_uuid TEXT NOT NULL REFERENCES template(uuid),
  template_name TEXT NOT NULL,          -- 生成时快照，模板改名不影响既有任务
  node_seq      INTEGER NOT NULL,
  offset_days   INTEGER NOT NULL,       -- 生成时从 template_node 复制
  base_date     TEXT NOT NULL,
  base_mode     TEXT NOT NULL CHECK (base_mode IN ('plan','actual')),
  due_date      TEXT NOT NULL,
  task_kind     TEXT NOT NULL,
  status        TEXT NOT NULL
                CHECK (status IN ('pending','done','skipped','cancelled')),
  origin        TEXT,
  updated_at    TEXT NOT NULL, deleted_at TEXT
);
CREATE UNIQUE INDEX ux_task_business
  ON task(visit_uuid, template_uuid, node_seq) WHERE deleted_at IS NULL;
CREATE INDEX ix_task_status_due ON task(status, due_date) WHERE deleted_at IS NULL;

CREATE TABLE record (
  uuid           TEXT PRIMARY KEY,
  task_uuid      TEXT NOT NULL UNIQUE REFERENCES task(uuid),
  contact_date   TEXT NOT NULL,
  channel        TEXT NOT NULL,
  connect_status TEXT NOT NULL
                 CHECK (connect_status IN ('connected','unreachable','wrong_number','refused')),
  symptom TEXT, adherence TEXT, need_revisit INTEGER,
  feedback       TEXT,                   -- v2：回访反馈（自由文本，主字段，对应真表那一列）；由 conclusion 改名而来，非空由应用层 validate 保证
  next_task_uuid TEXT REFERENCES task(uuid),
  updated_at     TEXT NOT NULL, deleted_at TEXT
);

CREATE TABLE task_reschedule (
  uuid          TEXT PRIMARY KEY,
  task_uuid     TEXT NOT NULL REFERENCES task(uuid),
  original_date TEXT NOT NULL,
  new_date      TEXT NOT NULL,
  changed_at    TEXT NOT NULL,
  reason        TEXT,
  updated_at    TEXT NOT NULL, deleted_at TEXT
);

CREATE TABLE local_reminder_state (
  date          TEXT PRIMARY KEY,       -- 本地日期 YYYY-MM-DD
  dismissed_at  TEXT,
  snoozed_until TEXT,
  updated_at    TEXT NOT NULL
);
```

**接口**

```rust
pub fn open(db_path: &Path) -> Result<Connection, StoreError>;
pub fn migrate(conn: &mut Connection) -> Result<(), StoreError>;
```

**算法步**

1. `open`：`Connection::open(db_path)`，随后 `PRAGMA foreign_keys=ON;` `PRAGMA journal_mode=WAL;` `PRAGMA busy_timeout=5000;`。
2. `migrate`：读 `PRAGMA user_version` 得 `current`。
3. 取 `MIGRATIONS` 中 `version > current` 的条目，按升序排列。
4. **全部待执行迁移包在一个事务里**：`BEGIN IMMEDIATE` → 逐条 `execute_batch` → 每条写 `PRAGMA user_version = <version>` → `COMMIT`。
5. 任一条失败：`ROLLBACK`，返回 `StoreError::Migration{version, source}`，`user_version` 保持原值。
6. 无待执行迁移时直接返回 `Ok(())`（no-op）。

#### Quality-Attribute Handling

- **INV-SLICE-STORE-01-1**：迁移成功后 `PRAGMA user_version == SCHEMA_VERSION`，且 `sqlite_master` 中八张表全部存在。
- **NEG-SLICE-STORE-01-1**：在 `0001_init.sql` 末尾注入 `CREATE TABLE patient (x TEXT);`（重名）。迁移必须整体失败并回滚，`user_version` 仍为 0，八张表一张都不存在。
- **INV-SLICE-STORE-01-2**：对已迁移的库重复调用 `migrate` 是 no-op —— 表结构与 `user_version` 都不变。
- **NEG-SLICE-STORE-01-2**：把 `MIGRATIONS` 改成无条件执行（去掉 `version > current` 过滤），第二次 `migrate` 必须因 `table patient already exists` 失败。
- **RED**：`cargo test --test store_schema` 中 `fresh_db_reaches_schema_version` 先红（`user_version` 读不到、`patient` 表不存在）。
- **边界**：空库首次迁移；已有库重复迁移；迁移中途断电（重启后 `PRAGMA integrity_check` 为 `ok`，且要么全建要么全无）。

### 9.2 SLICE-STORE-02 — patient / visit repository {#slice-store-02}

#### Implementation Spec

**数据结构**

```rust
pub struct PatientRepo<'a> { conn: &'a Connection }
pub struct VisitRepo<'a>   { conn: &'a Connection }

pub struct NewPatient { pub patient_no: Option<String>,   // v2：病人号，第一身份键
                        pub name: String, pub gender: Gender,
                        pub birth_date: Option<NaiveDate>, pub phone: Option<String>,
                        pub medical_no: Option<String>, pub note: Option<String> }

/// 命中既有患者时怎么办。**没有第三档「自动判断」**：静默覆盖一次，
/// 医生就再也分不清「库里的是我改的还是导入改的」（FR-005）。
pub enum MergePolicy {
    Skip,        // 默认：保留库中值，只返回既有 uuid
    Overwrite,   // 仅当用户逐条确认「覆盖更新」或打开了全局覆盖开关
}

pub enum UpsertOutcome { Created(Uuid), Existing(Uuid), Updated(Uuid) }
```

**接口**

```rust
impl<'a> PatientRepo<'a> {
    pub fn upsert(&self, p: &NewPatient, policy: MergePolicy)
        -> Result<UpsertOutcome, StoreError>;
    pub fn find_by_patient_no(&self, patient_no: &str) -> Result<Option<Patient>, StoreError>;
    pub fn find_by_phone(&self, phone: &str) -> Result<Option<Patient>, StoreError>;
    pub fn find_by_name_birth(&self, name: &str, birth: NaiveDate)
        -> Result<Option<Patient>, StoreError>;
    pub fn get(&self, uuid: Uuid) -> Result<Option<Patient>, StoreError>;   // 软删过滤
}

/// v2：`NewVisit` 加 `outpatient_no`（门诊号）、`report_date`（报告时间）、
/// `report_conclusion`（报告结论，自由文本）。就诊日期仍保留，二者不互相覆盖。
pub struct NewVisit { pub patient_uuid: Uuid, pub visit_date: Date, pub visit_type: String,
                      pub outpatient_no: Option<String>, pub report_date: Option<Date>,
                      pub report_conclusion: Option<String>, /* …原有字段 */ }

impl<'a> VisitRepo<'a> {
    /// `seq_no` 由调用方决定：默认 1；人工选「另建一条就诊」时传 2、3 …
    /// 本层不自行推导，否则同类型同日的第二次真实就诊会被悄悄合并。
    pub fn insert(&self, v: &NewVisit, seq_no: i32) -> Result<Uuid, StoreError>;
    /// 该患者在该日期该类型下已用的最大 seq_no（0 表示还没有）。
    pub fn max_seq_no(&self, patient: Uuid, date: NaiveDate, kind: &str)
        -> Result<i32, StoreError>;
    /// 作废：软删 visit，并在**同一事务**内把其名下 pending task 置 cancelled。
    pub fn void(&self, visit_uuid: Uuid, reason: &str) -> Result<usize, StoreError>;
}
```

**算法步 — `PatientRepo::upsert`**

1. **前置校验**：`patient_no`、`phone`、`birth_date` 三者皆空 → 返回 `StoreError::PatientKeyMissing`（FR-001）。
2. 若 `patient_no` 有值：`find_by_patient_no`；命中则进入第 4 步（**第一身份键** —— 同一患者的多份报告共用一个病人号）。
3. 否则若 `phone` 有值：`find_by_phone`；再否则 `find_by_name_birth`；命中则进入第 4 步。
4. **命中既有行时按 `policy` 分派**：
   - `MergePolicy::Skip` → **不动库**，返回 `Existing(uuid)`。字段差异由 M-IMPORT 的冲突行机制呈现给医生，本层不判断、不合并。
   - `MergePolicy::Overwrite` → `UPDATE` 非空字段 + `updated_at`，返回 `Updated(uuid)`。
5. 都未命中：生成 `Uuid::new_v4()`，`INSERT`，返回 `Created(uuid)`。
6. 唯一索引冲突（`SQLITE_CONSTRAINT_UNIQUE`）→ 转成 `StoreError::PatientConflict{field}`，不吞掉（并发两个 `Skip` 同时落库时，后者必须拿到冲突而不是产生两行）。

**算法步 — `VisitRepo::void`**

1. `BEGIN IMMEDIATE`
2. `UPDATE visit SET deleted_at = now WHERE uuid = ? AND deleted_at IS NULL`
3. 若影响 0 行 → `ROLLBACK`，返回 `StoreError::NotFound`
4. `UPDATE task SET status='cancelled', updated_at=now WHERE visit_uuid = ? AND status='pending' AND deleted_at IS NULL`
5. `COMMIT`，返回被取消的 task 数

**软删过滤**：所有查询一律带 `deleted_at IS NULL`。该条件只在 `store/guard.rs` 的 `LIVE` 常量里出现一次，repository 用 `format!` 拼接，禁止调用方自行拼写。

#### Quality-Attribute Handling

- **INV-SLICE-STORE-02-0**（v2）：同一 `patient_no` 的两次 `upsert` 归到同一行（`Existing`），不新建。
- **NEG-SLICE-STORE-02-0**（v2）：把 `find_by_patient_no` 分支去掉后，同一病人号第二份报告会新建一行，断言报红。
- **INV-SLICE-STORE-02-1**：不存在「病人号、手机号、出生日期皆空」的 patient 行。
- **NEG-SLICE-STORE-02-1**：直接 `INSERT` 一行 `phone=NULL, birth_date=NULL` 必须被 `upsert` 拒绝并返回 `PatientKeyMissing`；绕过 `upsert` 用裸 SQL 插入时，`ux_patient_name_birth` 的 `WHERE` 子句不成立，需由 `upsert` 的前置校验兜住 —— 用例断言错误信息含字段名。
- **INV-SLICE-STORE-02-2**：作废 visit 后，不存在指向该 visit 且 `status='pending'` 的 task。
- **NEG-SLICE-STORE-02-2**：构造一条「绕过 `void`、直接软删 visit」的写入，随后查询「该 visit 名下 pending task」必须查得出来 —— 证明级联不是自动的，只能靠 `void` 这个唯一入口。
- **INV-SLICE-STORE-02-3**：`MergePolicy::Skip` 下，命中既有患者时库中该行**逐字节不变**（除 `updated_at` 外）。
- **NEG-SLICE-STORE-02-3**：把 `Skip` 分支实现成「照旧 UPDATE」后，同一手机号第二次 `upsert` 必须改掉库里的 `note`，用例报红 —— 这就是 FR-005 禁止的静默覆盖。
- **INV-SLICE-STORE-02-5**：同一 `(patient_uuid, visit_date, visit_type)` 下，`seq_no` 从 1 起连续无重复。
- **NEG-SLICE-STORE-02-5**：`insert(.., 1)` 两次必须撞 `ux_visit_business`；第二次改用 `max_seq_no + 1 = 2` 必须成功。
- **INV-SLICE-STORE-02-4**：软删后的 patient 不出现在任何 `find_*` 结果里。
- **NEG-SLICE-STORE-02-4**：把 `LIVE` 常量改成空串后，`find_by_phone` 必须返回已软删的行。
- **RED**：`cargo test --test store_patient_visit` 的 `void_cascades_pending_tasks` 先红（`void` 未实现）。
- **边界**：手机号带前导空格（归一在 M-IMPORT，本层只存已归一值）；同一患者两次就诊产生两条互不影响的链（FR-002）；并发两次 `upsert` 同一手机号，后者拿到 `PatientConflict` 而不是产生两行。

### 9.3 SLICE-STORE-03 — template / template_node / task repository {#slice-store-03}

#### Implementation Spec

**接口**

```rust
impl<'a> TemplateRepo<'a> {
    pub fn list_active(&self) -> Result<Vec<Template>, StoreError>;
    pub fn nodes(&self, template_uuid: Uuid) -> Result<Vec<TemplateNode>, StoreError>;
}

impl<'a> TaskRepo<'a> {
    pub fn insert_many(&self, tasks: &[NewTask]) -> Result<Vec<Uuid>, StoreError>;
    pub fn due_on(&self, date: NaiveDate) -> Result<Vec<TaskView>, StoreError>;
    pub fn overdue(&self, today: NaiveDate) -> Result<Vec<TaskView>, StoreError>;
    pub fn set_status(&self, uuid: Uuid, status: TaskStatus) -> Result<(), StoreError>;
}
```

**算法步 — `due_on` / `overdue`（架构不变量「今日与逾期不相交」的实现点）**

1. `due_on(d)`：`WHERE status='pending' AND due_date = ? AND deleted_at IS NULL`
2. `overdue(t)`：`WHERE status='pending' AND due_date < ? AND deleted_at IS NULL`
3. 两个条件**互斥**（`=` vs `<`），交集必然为空 —— 这是架构不变量 4 的结构性保证，不靠调用方去重。

**算法步 — `insert_many`**

1. `BEGIN IMMEDIATE`
2. 逐条 `INSERT INTO task`，`offset_days` 从传入的 `NewTask` 取（已在 M-SCHEDULE 从 `template_node` 复制）
3. 任一条命中 `ux_task_business` → 整批 `ROLLBACK`，返回 `StoreError::TaskDuplicate{visit, template, seq}`
4. `COMMIT`，返回新建 uuid 列表

**`TaskView`** 是只读投影：`task` 左连 `visit` 左连 `patient`，供清单与时间线使用，避免领域层拼 SQL。

#### Quality-Attribute Handling

- **INV-SLICE-STORE-03-1**：同一 `(visit_uuid, template_uuid, node_seq)` 在未软删的 task 中至多一行。
- **NEG-SLICE-STORE-03-1**：对同一 visit 重复 `insert_many` 同一模板同一 node_seq，第二次必须返回 `TaskDuplicate` 且不新增行。
- **INV-SLICE-STORE-03-2**：`due_on(d)` 与 `overdue(d)` 的结果集交集为空。
- **NEG-SLICE-STORE-03-2**：把 `overdue` 的条件从 `<` 改成 `<=` 后，一条 `due_date = today` 的 pending task 必须同时出现在两个集合里，交集断言报红。
- **RED**：`cargo test --test store_task` 的 `today_and_overdue_are_disjoint` 先红。
- **边界**：`offset_days = 0`（当天到期）；跨月/跨年；`template_name` 快照在模板改名后不变。

### 9.4 SLICE-STORE-04 — record repository 与事务原语 {#slice-store-04}

#### Implementation Spec

**接口**

```rust
pub struct RecordRepo<'a> { conn: &'a Connection }

/// 回访登记的单事务编排。三步要么全成、要么全不成（架构不变量 5：写入原子性）。
pub fn register_followup(
    conn: &mut Connection,
    req: &RegisterRequest,
    next_task: Option<NewTask>,     // 由 M-SCHEDULE 算好传入；None = 结束随访
) -> Result<RegisterOutcome, StoreError>;
```

**算法步**

1. `BEGIN IMMEDIATE`
2. 校验目标 task 存在且 `status='pending'`；否则 `ROLLBACK` + `StoreError::TaskNotPending`
3. `INSERT INTO record (...)`
4. `UPDATE task SET status='done' WHERE uuid = ?`
5. 若 `next_task` 为 `Some`：`INSERT INTO task`；`UPDATE record SET next_task_uuid = ?`
   若为 `None`（结束随访）：不插入，`next_task_uuid` 保持 NULL（架构不变量 3：后继为 0）
6. `COMMIT`，返回 `RegisterOutcome { record_uuid, next_task_uuid }`

**为什么事务边界只在这里**：领域层（M-FOLLOWUP）只做编排与校验，不持有连接。它拿到的是「一次调用」，事务的原子性由本函数独占，避免嵌套事务。

#### Quality-Attribute Handling

- **INV-SLICE-STORE-04-1**：`register_followup` 返回 `Ok` 时，`record` 恰好多 1 行、原 task 为 `done`、`next_task_uuid` 与新建 task 一致；返回 `Err` 时六张业务表计数与调用前完全一致。
- **NEG-SLICE-STORE-04-1**：在第 5 步注入 `panic!`/返回 `Err`（用 `#[cfg(test)]` 的故障注入点），事务必须回滚 —— 断言 `record` 计数未变、原 task 仍为 `pending`。
- **INV-SLICE-STORE-04-2**：结束随访（`next_task = None`）后，该 record 的 `next_task_uuid` 为 NULL，且该链不再有 pending task。
- **NEG-SLICE-STORE-04-2**：把三步拆成三条独立写入（各自 `COMMIT`）后，同一注入必须留下「有 record、task 仍 pending」的半成品，用例报红。
- **RED**：`cargo test --test store_record` 的 `register_rolls_back_on_failure` 先红。
- **边界**：同一 task 并发两次登记 —— 第二次因 `record.task_uuid` 唯一约束失败并回滚；`next_task` 的 `due_date` 早于今天（补访）。

### 9.5 SLICE-STORE-05 — 数据保全 {#slice-store-05}

#### Implementation Spec

**接口**

```rust
pub struct BackupMeta { pub schema_version: i32, pub app_version: String,
                       pub created_at: String, pub checksum: String }

pub fn create_backup(conn: &Connection, out: &Path, passphrase: &str)
    -> Result<BackupMeta, StoreError>;
pub fn restore_backup(db_path: &Path, src: &Path, passphrase: &str)
    -> Result<BackupMeta, StoreError>;
pub fn clear_all_data(conn: &mut Connection, confirmed: bool) -> Result<(), StoreError>;
pub fn data_dir() -> Result<PathBuf, StoreError>;
```

**算法步 — `create_backup`**

1. `PRAGMA wal_checkpoint(TRUNCATE)` 让 WAL 落盘
2. 读库文件字节 → 计算 `sha256`
3. 组装 `BackupMeta`，与库字节一起序列化为单文件：`magic(8) | version(4) | meta_len(4) | meta_json | ciphertext`
4. 用 `passphrase` 派生密钥（Argon2id，salt 存 meta），`AES-256-GCM` 加密库字节，nonce 存 meta
5. 原子写：先写 `out.tmp` 再 `rename`

**算法步 — `restore_backup`**

1. 读 magic 与 version；不匹配 → `BackupIncompatible`
2. 解密；GCM 认证失败 → `BackupTampered`（**任意 1 字节改动都会失败**）
3. 校验 `meta.checksum` 与解密后字节的 sha256 一致；不一致 → `BackupTampered`
4. 校验 `meta.schema_version <= SCHEMA_VERSION`；更高 → `BackupFromNewerSchema`（拒绝而不是静默丢字段）
5. 把字节写到 `db_path.tmp`；**换文件前先删掉 `db_path` 旁边的 `-wal` / `-shm` / `-journal`**
   （残留 sidecar 会被 SQLite 回放到刚还原的库上，把新数据写坏 —— 跨平台一致的正确性问题）；
   再 `rename` 覆盖；随后跑 `migrate` 补齐版本差
6. **还原时不得有打开的连接**：`rename` 覆盖一个仍被打开的文件在 Windows 上失败（sharing violation），
   在 macOS/Linux 上成功 —— 同一份代码行为不同的陷阱。桌面外壳的 `restore_backup` 命令不开连接
   （`AppState` 只存路径）；任何调用方在还原前必须先关掉自己的 `Db`（用例里显式 `drop(db)`）

**算法步 — `clear_all_data`**

1. `confirmed == false` → `StoreError::ConfirmationRequired`，不执行任何 SQL
2. `BEGIN IMMEDIATE` → 八张表 `DELETE FROM`（按外键反序）→ `COMMIT`

**`data_dir()`**：按平台解析用户数据目录（同一份代码，不靠用户配置）：
- Windows：`%LOCALAPPDATA%\Folu`（`LOCALAPPDATA`，缺省 `USERPROFILE`）
- macOS：`~/Library/Application Support/Folu`
- Linux：`$XDG_DATA_HOME/Folu`，缺省 `~/.local/share/Folu`

库文件为 `dir/Folu/folu.sqlite3`；启动时断言该路径**不含** `Temp`/`tmp` 段（NFR-006）。
SQLite 通过 `libsqlite3-sys` 的 `bundled` 特性静态编译（Windows 没有系统 libsqlite3）。

#### Quality-Attribute Handling

- **INV-SLICE-STORE-05-1**：备份文件在不知道 `passphrase` 的情况下，无法从中还原出任何明文患者姓名。
- **NEG-SLICE-STORE-05-1**：去掉加密（直接写明文库字节）后，用 `grep` 在备份文件里必须能命中一个已知患者姓名 —— 用例断言「命中即失败」。
- **INV-SLICE-STORE-05-2**：备份文件被改动任意 1 个字节后，`restore_backup` 必须返回 `BackupTampered` 且不修改 `db_path`。
- **INV-SLICE-STORE-05-5**：还原前库旁存在 `-wal` / `-shm` / `-journal` 时，`restore_backup` 成功后这些文件必须已消失。
- **NEG-SLICE-STORE-05-5**：把 sidecar 清理去掉后，还原后残留的 `-wal` 仍在，断言报红。
- **NEG-SLICE-STORE-05-2**：把 GCM 认证关掉（改用无认证模式）后，同一篡改必须被静默接受，用例报红。
- **INV-SLICE-STORE-05-3**：`clear_all_data(confirmed=false)` 不执行任何 SQL，八表计数不变；`confirmed=true` 后八表计数全为 0。
- **NEG-SLICE-STORE-05-3**：把 `confirmed` 参数忽略（恒执行）后，未确认调用必须清空数据，用例报红。
- **INV-SLICE-STORE-05-4**：`data_dir()` 返回的路径不含 `tmp`/`Temp` 段。
- **NEG-SLICE-STORE-05-4**：把 `data_dir()` 改成 `std::env::temp_dir()` 后，路径断言必须报红。
- **RED**：`cargo test --test store_backup` 的 `tampered_backup_is_rejected` 先红。
- **边界**：空库备份；跨 schema 版本的备份（低版本可还原 + 自动迁移，高版本拒绝）；`passphrase` 为空串（拒绝，`StoreError::PassphraseRequired`）。

## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| d-1 | §9.4 只写了「事务边界只在这里」，没写「被外层事务包住时怎么办」。实施期 `M-IMPORT` 的 `commit` 已开事务，再调 `insert_many` 时 SQLite 报 `cannot start a transaction within a transaction`，整行被回滚、`written=0` | code-fix → 已闭合 | 存储层所有写方法改为 `SAVEPOINT <name>` / `RELEASE` / `ROLLBACK TO`：顶层调用时 savepoint 自身开启事务，嵌套时自动成为子事务，语义不变。涉及 `TaskRepo::insert_many` / `TaskRepo::reschedule` / `VisitRepo::void` / `register_followup` / `clear_all_data`。**新增约束**：repository 的写方法必须可嵌套，不得假设自己拥有最外层事务 |
