//! 八张表的 DDL 与 schema 版本。**本项目唯一允许写 DDL 的地方。**
//!
//! 与 `V0-ARCH-001#data-model` 逐字对应。改动这里必须同时 +
//! `SCHEMA_VERSION` 并追加一条迁移，否则老库升不上来。

/// 当前 schema 版本。任何 DDL 变更都必须 +1 并追加一条 `MIGRATIONS`。
pub const SCHEMA_VERSION: i32 = 3;

/// `0001_init.sql` 的内容。六张业务表 + 两张辅助表。
pub const MIGRATION_0001: &str = r#"
CREATE TABLE patient (
  uuid       TEXT PRIMARY KEY,
  name       TEXT NOT NULL,
  gender     TEXT NOT NULL CHECK (gender IN ('男','女','未知')),
  birth_date TEXT,
  phone      TEXT,
  medical_no TEXT,
  note       TEXT,
  updated_at TEXT NOT NULL,
  deleted_at TEXT
);
CREATE UNIQUE INDEX ux_patient_phone ON patient(phone)
  WHERE phone IS NOT NULL AND deleted_at IS NULL;
CREATE UNIQUE INDEX ux_patient_name_birth ON patient(name, birth_date)
  WHERE phone IS NULL AND birth_date IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE visit (
  uuid            TEXT PRIMARY KEY,
  patient_uuid    TEXT NOT NULL REFERENCES patient(uuid),
  visit_date      TEXT NOT NULL,
  visit_type      TEXT NOT NULL,
  seq_no          INTEGER NOT NULL DEFAULT 1,
  chief_complaint TEXT,
  diagnosis       TEXT,
  endoscopy       TEXT,
  pathology       TEXT,
  hp_status       TEXT,
  treatment       TEXT,
  memo            TEXT,
  updated_at      TEXT NOT NULL,
  deleted_at      TEXT
);
CREATE UNIQUE INDEX ux_visit_business
  ON visit(patient_uuid, visit_date, visit_type, seq_no) WHERE deleted_at IS NULL;

CREATE TABLE template (
  uuid       TEXT PRIMARY KEY,
  name       TEXT NOT NULL,
  basis      TEXT,
  is_active  INTEGER NOT NULL DEFAULT 1,
  updated_at TEXT NOT NULL,
  deleted_at TEXT
);
CREATE UNIQUE INDEX ux_template_name ON template(name) WHERE deleted_at IS NULL;

CREATE TABLE template_node (
  uuid          TEXT PRIMARY KEY,
  template_uuid TEXT NOT NULL REFERENCES template(uuid),
  seq           INTEGER NOT NULL,
  offset_days   INTEGER NOT NULL CHECK (offset_days >= 0),
  task_kind     TEXT NOT NULL,
  script        TEXT,
  updated_at    TEXT NOT NULL,
  deleted_at    TEXT
);
CREATE UNIQUE INDEX ux_template_node_seq ON template_node(template_uuid, seq)
  WHERE deleted_at IS NULL;

CREATE TABLE task (
  uuid          TEXT PRIMARY KEY,
  visit_uuid    TEXT NOT NULL REFERENCES visit(uuid),
  template_uuid TEXT NOT NULL REFERENCES template(uuid),
  template_name TEXT NOT NULL,
  node_seq      INTEGER NOT NULL,
  offset_days   INTEGER NOT NULL,
  base_date     TEXT NOT NULL,
  base_mode     TEXT NOT NULL CHECK (base_mode IN ('plan','actual')),
  due_date      TEXT NOT NULL,
  task_kind     TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('pending','done','skipped','cancelled')),
  origin        TEXT,
  updated_at    TEXT NOT NULL,
  deleted_at    TEXT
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
  symptom        TEXT,
  adherence      TEXT,
  need_revisit   INTEGER,
  conclusion     TEXT,
  next_task_uuid TEXT REFERENCES task(uuid),
  updated_at     TEXT NOT NULL,
  deleted_at     TEXT
);

CREATE TABLE task_reschedule (
  uuid          TEXT PRIMARY KEY,
  task_uuid     TEXT NOT NULL REFERENCES task(uuid),
  original_date TEXT NOT NULL,
  new_date      TEXT NOT NULL,
  changed_at    TEXT NOT NULL,
  reason        TEXT,
  updated_at    TEXT NOT NULL,
  deleted_at    TEXT
);

CREATE TABLE local_reminder_state (
  date          TEXT PRIMARY KEY,
  dismissed_at  TEXT,
  snoozed_until TEXT,
  updated_at    TEXT NOT NULL
);
"#;

/// v2：对齐医生真实在用的**回访登记表**（`患者姓名|报告时间|病人号|门诊号|电话号码|
/// 回访时间|回访反馈|报告结论`）。
///
/// 只**加列**，不动旧列：就诊日期、模板、任务、到期日全都保留 —— 那张表是医生用来
/// 登记回访的表，不是全部内容。
pub const MIGRATION_0002: &str = r#"
ALTER TABLE patient ADD COLUMN patient_no TEXT;
CREATE UNIQUE INDEX ux_patient_no ON patient(patient_no)
  WHERE patient_no IS NOT NULL AND deleted_at IS NULL;

ALTER TABLE visit ADD COLUMN outpatient_no TEXT;
ALTER TABLE visit ADD COLUMN report_date TEXT;
ALTER TABLE visit ADD COLUMN report_conclusion TEXT;
CREATE UNIQUE INDEX ux_visit_outpatient_no ON visit(outpatient_no)
  WHERE outpatient_no IS NOT NULL AND deleted_at IS NULL;

-- 回访反馈：与真表同名，取代原来的 conclusion，是 record 的主字段。
ALTER TABLE record RENAME COLUMN conclusion TO feedback;
"#;

/// v3：回访登记新增两项结构化字段（SLICE-FOLLOW-08）——
/// 是否查 Hp（`hp_tested` 1/0/NULL）与其结果（`hp_result` positive/negative），
/// 是否病检（`biopsy_done` 1/0/NULL）与其结果（`biopsy_result` 自由文本）。
///
/// 只**加列**，旧记录四列为 NULL（未填）。
pub const MIGRATION_0003: &str = r#"
ALTER TABLE record ADD COLUMN hp_tested INTEGER;
ALTER TABLE record ADD COLUMN hp_result TEXT;
ALTER TABLE record ADD COLUMN biopsy_done INTEGER;
ALTER TABLE record ADD COLUMN biopsy_result TEXT;
"#;

/// `(version, sql)`。按 version 升序执行；必须从 1 连续到 `SCHEMA_VERSION`。
pub const MIGRATIONS: &[(i32, &str)] =
    &[(1, MIGRATION_0001), (2, MIGRATION_0002), (3, MIGRATION_0003)];

/// 八张表的表名（备份、清空、统计都用它，避免各处硬编码）。
pub const TABLES: [&str; 8] = [
    "patient",
    "visit",
    "template",
    "template_node",
    "task",
    "record",
    "task_reschedule",
    "local_reminder_state",
];

/// 六张业务表（备份/清空的计数口径；`local_reminder_state` 与 `task_reschedule`
/// 不属业务数据，见 `V0-ARCH-001#data-model`）。
pub const BUSINESS_TABLES: [&str; 6] = [
    "patient",
    "visit",
    "template",
    "template_node",
    "task",
    "record",
];
