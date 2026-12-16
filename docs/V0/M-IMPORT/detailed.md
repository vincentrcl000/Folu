---
knowledge_id: V0-DETAIL-IMPORT-001
version: 0.1.0
status: draft
review_status: pending
category: detailed
phase: M-IMPORT 名单导入
implementation_status: not_started
owner: 医生（使用者本人）
last_updated: 2026-12-01
depends_on: V0-DESIGN-IMPORT-001#slices
---

# V0-DETAIL-IMPORT-001 详细设计：名单导入

> 本文件的切片清单必须与 `V0-DESIGN-IMPORT-001#slices` **完全一致**。
>
> 导入是**日常入口**（D1 裁决），不是一次性迁移工具：医生每天都会导一次名单，
> 所以「重导不产生重复」与「错误能定位到第几行」比「导得快」重要得多。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|
| <code>SLICE-IMPORT-01</code> | §9.1 | 读表与表头映射（列序不敏感、别名） |
| <code>SLICE-IMPORT-02</code> | §9.2 | 脏数据规范化 |
| <code>SLICE-IMPORT-03</code> | §9.3 | 行级校验与三向分拣 |
| <code>SLICE-IMPORT-04</code> | §9.4 | 幂等与冲突人工确认 |
| <code>SLICE-IMPORT-05</code> | §9.5 | 预览确认与合法行单事务提交 |
| <code>SLICE-IMPORT-06</code> | §9.6 | 错误回执（行号 / 列名 / 原值 / 原因） |

### 9.1 SLICE-IMPORT-01 — 读表与表头映射 {#slice-import-01}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/import/reader.rs`）

```rust
/// 导入器认识的字段。表头映射的输出是「每个字段 → 第几列」。
#[derive(Copy, Clone, Eq, PartialEq, Hash)]
pub enum Field {
    Name, Gender, BirthDate, Phone, MedicalNo,
    // ---- v2：医生真实回访登记表的列 ----
    PatientNo,          // 病人号（HIS 主索引）
    OutpatientNo,       // 门诊号
    ReportDate,         // 报告时间
    ReportConclusion,   // 报告结论（自由文本，可含多个诊断项）
    FollowupTime,       // 回访时间（登记表待填列）
    FollowupFeedback,   // 回访反馈（登记表待填列）
    // ---- 原有结构化列（仍接受，可选）----
    VisitDate, VisitType, ChiefComplaint, Diagnosis,
    Endoscopy, Pathology, HpStatus, Treatment, NextPlan, TemplateName,
}

pub struct Sheet { pub header_row: usize, pub headers: Vec<String>,
                   pub rows: Vec<(usize, Vec<String>)> }   // (Excel 行号, 单元格)
pub type ColumnMap = HashMap<Field, usize>;
```

**别名表**（`ALIASES`，归一化后比较：去空格、去全角、转小写）

| Field | 接受的表头写法 |
|:--|:--|
| `Name` | 姓名、患者姓名、患者姓名、name |
| `Phone` | 手机号、手机、联系电话、电话、手机号码、电话号码 |
| `PatientNo` | 病人号、患者号、病人编号、患者编号 |
| `OutpatientNo` | 门诊号、门诊编号 |
| `ReportDate` | 报告时间、报告日期 |
| `ReportConclusion` | 报告结论 |
| `FollowupTime` | 回访时间、回访日期 |
| `FollowupFeedback` | 回访反馈、回访记录、回访结果 |
| `BirthDate` | 出生日期、生日、出生年月 |
| `VisitDate` | 就诊日期、就诊时间、来诊日期 |
| `VisitType` | 就诊类型、类型、就诊方式 |
| `Diagnosis` | 诊断、初步诊断、临床诊断 |
| `HpStatus` | Hp状态、HP、幽门螺杆菌 |
| `TemplateName` | 回访模板名、随访模板、模板 |
| 其余 | 与中文字段名同名（性别 / 病历号 / 主诉 / 内镜所见 / 病理 / 治疗方案 / 下次复查建议） |

**接口**

```rust
pub fn read_sheet(path: &Path) -> Result<Sheet, ImportError>;
pub fn map_headers(sheet: &Sheet) -> Result<ColumnMap, ImportError>;
```

**算法步 — `read_sheet`**

1. 用 `calamine` 打开工作簿，取**第一个**工作表。
2. 在前 10 行里找表头行：命中已知字段名 ≥ 3 个的那一行即表头。**表头上方的跨列标题行**
   （如「2024年1月1日—2026年10月22日萎缩性胃炎C-3、C级名单（2026年无复诊记录）」）必须跳过，
   不能当数据行 —— 真表首行就是这种合并标题。
3. **合并单元格向下填充**：真表里同一患者的 姓名 / 病人号 / 电话号码 是纵向合并的
   （只有首行有值，其余行为空）。读表时按合并区域把值填到覆盖的每一行；否则同一患者的
   第二份报告会被判成「姓名为空」。横向合并的回访时间 / 回访反馈同理（按行填充）。
4. 表头之上与之后的行筛掉全空行；保留每行的 **Excel 原始行号**（1 基），后续回执全靠它。
5. 单元格统一按「显示字符串」取值，不做任何格式转换（转换属于 §9.2）。

**算法步 — `map_headers`**

1. 对每个表头做归一化，查 `ALIASES` 得 `Field`。
2. **必需字段**：`Name` + `VisitDate`（或 `ReportDate` 其一 —— 真表只有报告时间）。
   缺任一个 → `ImportError::MissingColumn(field)`，**在读表阶段就失败**，不把问题带到行校验。
3. 可选字段缺失允许；对应列记为 `None`，后续该字段一律取默认值 / 空。
4. 同一 `Field` 出现多列（如同时有「手机」和「联系电话」）→ 取**最左**一列，并记一条 `Warning::DuplicateColumn`。

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-01-1**：打乱列顺序后的 `ColumnMap` 与标准顺序的 `ColumnMap` 描述同一组字段列。
- **NEG-SLICE-IMPORT-01-1**：把映射实现成「按下标取列」后，打乱顺序的样本必须把姓名读成日期，`INV` 断言报红。
- **INV-SLICE-IMPORT-01-2**：缺 `Name` 或 `VisitDate` 列时，`map_headers` 返回 `MissingColumn` 且**不产生任何 `Sheet` 行处理结果**。
- **NEG-SLICE-IMPORT-01-2**：把缺列改成「用空串补上」后，`map_headers` 必须返回 `Ok`，断言「必须报错」报红 —— 否则整批 500 行会全被记成「姓名为空」的无效行，医生看到的是一堆无意义的错误。
- **RED**：`cargo test --test import_reader` 的 `alias_headers_are_mapped` 先红。
- **边界**：表头有标题行（第 2 行才是表头）；表头含空格与全角括号；只有表头没有数据行（合法，返回 0 行）；`.xls` 与 `.xlsx` 两种后缀。

### 9.2 SLICE-IMPORT-02 — 脏数据规范化 {#slice-import-02}

#### Implementation Spec

**接口**（`src-tauri/src/domain/import/normalize.rs`）

```rust
pub fn norm_text(raw: &str) -> String;              // 全角→半角、trim、合并内部空白
pub fn norm_phone(raw: &str) -> Result<String, RowError>;
pub fn norm_date(raw: &str) -> Result<NaiveDate, RowError>;
pub fn norm_gender(raw: &str) -> Result<Gender, RowError>;
```

**算法步 — `norm_text`**

1. 全角字符（U+FF01–U+FF5E）→ 半角（减 0xFEE0）；全角空格 U+3000 → 半角空格。
2. 去首尾空白；连续空白合并为一个空格。
3. 去零宽字符（U+200B / U+FEFF）。

**算法步 — `norm_phone`**

1. 先 `norm_text`。
2. 去掉 `-`、空格、`(`、`)`。
3. 若形如 `1.38E+10` / `1.38e10`（Excel 把长数字转科学计数法）→ 用 `f64` 解析后取整数部分再格式化，
   并与原串长度比对：解析结果不是 11 位 → `RowError::PhoneFormat`。
4. 若以 `+86` / `0086` 开头 → 去掉前缀。
5. 结果必须匹配 `^1[3-9]\d{9}$`；否则 `RowError::PhoneFormat { raw }`。
6. **不去前导 0**：手机号没有前导 0；若出现（说明是座机）→ `PhoneFormat`。

**算法步 — `norm_date`**

按顺序尝试，第一个成功者胜出：

1. `YYYY-MM-DD` / `YYYY/M/D` / `YYYY.M.D`（分隔符任意，月日可 1 或 2 位）
2. `YYYYMMDD`（8 位纯数字）
3. Excel 序列号（纯数字且 `20000 <= n <= 80000`）：`1899-12-30 + n 天`
4. `YYYY年M月D日`
5. 全部失败 → `RowError::DateUnparseable { raw }`

**算法步 — `norm_gender`**

`男 / M / male / 1` → `Gender::Male`；`女 / F / female / 2` → `Female`；空 → `Unknown`；其余 → `RowError::GenderUnknown`。

**顺序不可颠倒**：先规范化、后校验。否则「带空格的手机号」会在校验阶段被判非法，
医生看到的是「格式错误」，而真正的原因是空格。

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-02-1**：`norm_phone` 对同一手机号的 8 种写法（全角、带空格、带连字符、带 `+86`、科学计数法、带括号）返回同一个 11 位串。
- **NEG-SLICE-IMPORT-02-1**：关掉规范化（直接返回原串）后，这 8 种写法必须产生 ≥ 2 个不同结果，断言报红。
- **INV-SLICE-IMPORT-02-2**：`norm_date` 对 `2026/1/5`、`2026-01-05`、`20260105`、`2026年1月5日`、Excel 序列号（对应 2026-01-05 的那个值）返回同一个 `NaiveDate`。
- **NEG-SLICE-IMPORT-02-2**：去掉「Excel 序列号」这一分支后，该样本必须返回 `DateUnparseable`，断言报红。
- **INV-SLICE-IMPORT-02-3**：任何 `Ok` 返回的日期都在 `1900-01-01 ..= 2100-12-31` 内。
- **NEG-SLICE-IMPORT-02-3**：传入 `99999999`（既非 8 位日期也超出序列号范围）必须返回错误，不得回绕成某个未来日期。
- **RED**：`cargo test --test import_normalize` 的 `excel_serial_date_is_converted` 先红。
- **边界**：空字符串（→ `RowError`）；`2月30日`（→ `DateUnparseable`）；前导 0 的座机号（→ `PhoneFormat`）；`norm_text` 对纯空格串返回空串。

### 9.3 SLICE-IMPORT-03 — 行级校验与三向分拣 {#slice-import-03}

#### Implementation Spec

**数据结构**

```rust
pub struct RawRow { pub excel_line: usize, pub cells: Vec<String> }

pub struct ValidRow   { pub line: usize, pub patient: NewPatient, pub visit: NewVisit }
pub struct ErrorRow   { pub line: usize, pub errors: Vec<RowError> }
pub struct ConflictRow{ pub line: usize, pub incoming: ValidRow, pub existing: ExistingRef,
                        pub kind: ConflictKind }
pub enum ConflictKind { SameTypeSameDay, FieldMismatch }

pub struct Triage { pub valid: Vec<ValidRow>, pub errors: Vec<ErrorRow>,
                    pub conflicts: Vec<ConflictRow> }
```

**接口**

```rust
pub fn triage(rows: &[RawRow], map: &ColumnMap, db: &dyn Lookup)
    -> Triage;
```

`Lookup` 是只读探测接口（由 M-STORE 实现），提供 `find_patient` 与 `find_visit`。

**算法步**

1. **字段规则**（逐行）：`Name` 非空；`norm_phone` / `norm_date` / `norm_gender` 任一失败即记 `RowError`；
   `Phone` 与 `BirthDate` **至少其一**有值，否则 `RowError::PatientKeyMissing`。
2. **引用规则**：`TemplateName` 非空且能在库中查到模板 → 否则 `RowError::UnknownTemplate`。
   行里没有 `TemplateName` 时，用**默认回访模板** `default_template: Option<&str>` 补上
   —— 真表的 8 列里没有模板列，导入界面提供「默认回访模板」下拉，选中后用于所有未写模板的行。
   `triage_with_template(rows, map, db, default_template)` 是这个入口；`triage` 等价于传 `None`。
   两个都为空 → 只建就诊、不生成任务（只要「回访时间 / 回访反馈」两列也是空的）。
3. **行间规则**：本文件内 `(患者键, 就诊日期, 就诊类型)` 重复 → 后出现的记 `RowError::DuplicateInFile { first_line }`。
4. 通过前三步的行成为 `ValidRow`。
5. **冲突探测**（对每个 `ValidRow`）：`db.find_visit(patient, date, type)` 命中即冲突；
   `kind = SameTypeSameDay`；若同时其余字段与库中不一致 → `kind = FieldMismatch`。
   冲突行**同时**留在 `valid` 与 `conflicts` 里：它的归属由 §9.4 的人工决策决定。
6. 每行独立判定：一行有错**不影响**其它行成为 `ValidRow`。

**v2：登记表里已经填过的回访（回访时间 / 回访反馈）**
- 两列都为空 → 正常：生成待办任务，等待回访。
- 两列都有值 → 这份报告的回访已经登记过：按 `VisitRepo` 写入 record（回访时间 → `record.contact_date`；
  回访反馈 → `record.feedback`），并把对应 task 置为完成。这两个值来自真表，不是本程序写的。
- `FollowupFeedback` 为空而 `FollowupTime` 有值 → 记 `RowError::FollowupIncomplete`（有日期无反馈，不让它静默丢）。

**关键点**：分拣是**纯函数**，不写库。所有判定在内存完成，供预览展示。

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-03-1**：500 行样本（20 行分别违反必填 / 手机号格式 / 日期不可解析 / 诊断缺失 / 文件内重复）→ `valid.len() + errors.len() == 500`，且 `errors.len() == 20`。
- **NEG-SLICE-IMPORT-03-1**：删掉「文件内重复」这条行间规则后，`errors.len()` 必须变成 19，断言报红 —— 证明每类规则都真的在跑。
- **INV-SLICE-IMPORT-03-2**：`errors` 中每条的 `line` 都能对回原始 Excel 行号（1 基，含表头偏移）。
- **NEG-SLICE-IMPORT-03-2**：把 `line` 记成「数据行序号」后，第 37 行错误将报成 36，断言「等于原始行号」报红。
- **INV-SLICE-IMPORT-03-3**：`Phone` 与 `BirthDate` 皆空的行一定进 `errors`，不出现「静默丢弃」。
- **NEG-SLICE-IMPORT-03-3**：把该行改成用一个编造的默认手机号后，它会混进 `valid`，断言报红。
- **RED**：`cargo test --test import_triage` 的 `file_level_duplicate_is_reported` 先红。
- **边界**：全 500 行都非法（`valid` 为空，不得 panic）；同一行有 3 个错误（全部列出，不只第一条）；模板名大小写差异（按归一化比较）。

### 9.4 SLICE-IMPORT-04 — 幂等与冲突人工确认 {#slice-import-04}

#### Implementation Spec

**接口**

```rust
pub enum ConflictDecision { Skip, Overwrite, CreateNew }

pub struct Confirmations { pub by_line: HashMap<usize, ConflictDecision>,
                           pub global_overwrite: bool }   // 默认 false

pub fn resolve(conflicts: &[ConflictRow], c: &Confirmations) -> Resolved;
pub struct Resolved { pub to_write: Vec<ValidRow>, pub skipped: Vec<usize>,
                      pub pending: Vec<usize> }   // pending = 还没决策的
```

**算法步**

1. 对每个 `ConflictRow`：
   - `by_line` 有显式决策 → 用之。
   - 否则若 `global_overwrite && kind == FieldMismatch` → `Overwrite`。
   - 否则 → 进 `pending`（**不默认跳过**）。
2. `pending` 非空 → 调用方必须回到界面让医生逐条选；**提交入口在 `pending` 非空时拒绝执行**。
3. `Skip` → 记入 `skipped`，**不写库、不改库**。
4. `Overwrite` → `to_write` 里带上 `MergePolicy::Overwrite`。
5. `CreateNew` → 调 `VisitRepo::max_seq_no(patient, date, type) + 1` 作为 `seq_no` 插入新 visit。
   唯一索引是 `(patient_uuid, visit_date, visit_type, seq_no)`（已回写进
   `V0-ARCH-001#data-model` 与 `V0-DETAIL-STORE-001` §9.1），所以「同类型同日再来一次」
   是**可表达的数据**，不需要给 `visit_type` 加后缀这种脏办法。
6. 幂等保证：同一文件第二次导入，全部 `ConflictRow` 命中 `SameTypeSameDay` 且字段一致 → 全部 `Skip`，回执全部标「已存在」。

**关于 `seq_no`**：这是本片唯一的 schema 追加。它把「同类型同日真的发生了两次就诊」
这件事落成数据，而不是靠静默覆盖或报错挡住它。

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-04-1**：同一文件连续导入两次，第二次患者数增量 / 就诊数增量 / 任务数增量均为 0，且回执全部标记「已存在」。
- **NEG-SLICE-IMPORT-04-1**：把 `SameTypeSameDay` 的冲突处理改成默认 `CreateNew` 后，第二次导入必须新增行，三个增量断言报红。
- **INV-SLICE-IMPORT-04-2**：`pending` 非空时提交被拒，库不变。
- **NEG-SLICE-IMPORT-04-2**：把 `pending` 默认当成 `Skip` 后会静默通过提交；断言「必须拒绝」报红 —— 这正是 sr-001 修掉的「静默跳过」。
- **INV-SLICE-IMPORT-04-3**：同一患者同一日期同类型两条**真实**就诊（`CreateNew`）都入库，两条 visit 的 `seq_no` 分别为 1 与 2。
- **NEG-SLICE-IMPORT-04-3**：把 `seq_no` 固定为 1 后，第二条必须撞唯一索引失败，断言报红。
- **INV-SLICE-IMPORT-04-4**：`global_overwrite` 默认 `false` 时，`FieldMismatch` 不会被自动覆盖。
- **NEG-SLICE-IMPORT-04-4**：把默认值改成 `true` 后，字段不一致的行必须被静默覆盖，断言报红。
- **RED**：`cargo test --test import_idempotent` 的 `second_import_adds_nothing` 先红。
- **边界**：同一文件内既有文件内重复又有库冲突；`CreateNew` 再遇到第三条同类型同日（`seq_no=3`）；`global_overwrite=true` 但 `kind=SameTypeSameDay`（仍然要人工确认，开关只对 `FieldMismatch` 生效）。

### 9.5 SLICE-IMPORT-05 — 预览确认与合法行单事务提交 {#slice-import-05}

#### Implementation Spec

**接口**

```rust
pub struct Preview { pub valid_count: usize, pub error_count: usize,
                     pub conflict_count: usize, pub rows: Vec<PreviewRow> }

pub fn commit(conn: &mut Connection, plan: &CommitPlan) -> Result<Receipt, ImportError>;

pub struct CommitPlan { pub import_id: Uuid,
                        pub writes: Vec<ValidRow>,      // 只含已决行
                        pub decisions: Confirmations }
```

**算法步 — `commit`**

1. `BEGIN IMMEDIATE`
2. `PRAGMA defer_foreign_keys = ON`（允许先写 visit 再写 task 时的顺序容忍）
3. 逐条 `writes`：
   a. `patient_upsert(policy)` → uuid
   b. `visit_insert_or_create_new(decision)` → uuid
   c. 调 M-SCHEDULE `generate()` 得 `Vec<DraftTask>`，再 `task_insert_many()`
   d. 每行写入前 `SAVEPOINT row_<n>`：**行级校验已在外层完成**，此处的 savepoint 只用于
      「某一行在写入阶段撞约束」时把该行转成回执而**不拖累整批**（与 FR-005 一致）
4. 全部行处理完 → `COMMIT`
5. **进程被封杀 / 磁盘错 / SQLITE_FULL 等导致 `COMMIT` 未完成** → 事务整体回滚，
   重启后库中不存在半条记录。

**三种情形必须分开**（这是 FR-005 与 NFR-002 的交界，也是最容易写错的地方）：

| 失败类型 | 语义 | 结果 |
|:--|:--|:--|
| **行级校验失败** | 某行数据本身不合法（§9.3 已判定） | 该行进回执，**其余行照常入库**，批次提交 |
| **写入期约束冲突** | 行合法但落库时撞唯一索引（并发／库已变） | 该行 `ROLLBACK TO SAVEPOINT`，进回执，其余行继续 |
| **基础设施失败** | 进程被杀 / 磁盘满 / 事务提交失败 | **整批回滚**，重启后无半条 |

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-05-1**：500 行里 20 行非法时，入库行数 == 480，回执 20 条，批次成功。
- **NEG-SLICE-IMPORT-05-1**：把非法行也塞进同一事务并让它们失败 → 整批回滚，入库 0 行，断言「480」报红。
- **INV-SLICE-IMPORT-05-2**：写入期强杀进程（用 `#[cfg(test)]` 在 COMMIT 前 `std::process::abort()`）后重启，八表计数与导入前完全一致。
- **NEG-SLICE-IMPORT-05-2**：把整批事务改成逐行 `COMMIT` 后，同一强杀必须留下半批数据，断言报红。
- **INV-SLICE-IMPORT-05-3**：`Preview` 的三个计数之和 == 文件数据行数。
- **NEG-SLICE-IMPORT-05-3**：把冲突行从 `Preview` 里漏掉后，三者之和小于行数，断言报红。
- **INV-SLICE-IMPORT-05-4**：已提交的 `import_id` 不得重复提交（同一 `import_id` 第二次 `commit` 返回 `AlreadyCommitted`）。
- **NEG-SLICE-IMPORT-05-4**：双击「确认」两次时，若没有该守卫必须产生两批数据，断言报红。
- **RED**：`cargo test --test import_commit` 的 `killed_midway_leaves_nothing` 先红。
- **边界**：全部行都是冲突且都选 `Skip`（入库 0 行，回执 500 条「已存在」）；空文件（拒绝，`ImportError::EmptySheet`）；同一 `import_id` 并发两次提交。

### 9.6 SLICE-IMPORT-06 — 错误回执 {#slice-import-06}

#### Implementation Spec

**数据结构**

```rust
pub struct ReceiptLine {
    pub excel_line: usize,     // 原始行号，1 基
    pub column: Option<String>,// 出错的列名（整行性错误为 None）
    pub raw_value: String,     // 原始单元格内容，原样保留
    pub reason: String,        // 人读原因，中文
}

pub struct Receipt { pub import_id: Uuid, pub total: usize, pub written: usize,
                     pub lines: Vec<ReceiptLine> }

pub fn to_csv(r: &Receipt) -> String;      // UTF-8 BOM + CRLF
```

**算法步 — `to_csv`**

1. 首三字节写 UTF-8 BOM（`EF BB BF`）：否则 Excel 打开中文乱码。
2. 行以 `CRLF` 结尾（Excel 兼容）。
3. 五个列：`行号,列名,原始值,原因`。
4. 含 `,`、`"`、换行的字段用双引号包裹，内部 `"` 转义为 `""`。
5. `raw_value` **不做任何清洗**：医生要靠它回 Excel 里定位。

**算法步 — `reason` 的生成**

`RowError` → 中文文案的**唯一**映射点：

| RowError | reason |
|:--|:--|
| `PhoneFormat{raw}` | `手机号格式不正确（{raw}）` |
| `DateUnparseable{raw}` | `日期无法解析（{raw}）` |
| `PatientKeyMissing` | `手机号与出生日期至少填一个` |
| `UnknownTemplate{name}` | `模板「{name}」不存在` |
| `DuplicateInFile{first_line}` | `与第 {first_line} 行重复` |
| `GenderUnknown{raw}` | `性别「{raw}」无法识别` |

#### Quality-Attribute Handling

- **INV-SLICE-IMPORT-06-1**：`Receipt.lines.len()` == `Preview.error_count` == 回执 CSV 的数据行数。
- **NEG-SLICE-IMPORT-06-1**：把整行性错误合并成一行（「共 20 处错误」）后，条数断言报红 —— 医生就无法逐条修。
- **INV-SLICE-IMPORT-06-2**：每条 `ReceiptLine` 的 `excel_line` 与 `raw_value` 能在原始文件里定位到同一个单元格。
- **NEG-SLICE-IMPORT-06-2**：把 `raw_value` 换成规范化后的值后，`1380013800` 这类错误值将无法在 Excel 里被检索到，断言「原样保留」报红。
- **INV-SLICE-IMPORT-06-3**：`to_csv` 输出的前三个字节为 `EF BB BF`。
- **NEG-SLICE-IMPORT-06-3**：去掉 BOM 后，用 Excel 打开必须乱码 —— 用例断言「前 3 字节 == BOM」报红。
- **INV-SLICE-IMPORT-06-4**：`raw_value` 含逗号或引号时，CSV 仍能被解析回原值。
- **NEG-SLICE-IMPORT-06-4**：去掉转义后，含逗号的值会被拆成两列，往返解析断言报红。
- **RED**：`cargo test --test import_receipt` 的 `csv_has_bom` 先红。
- **边界**：零错误（CSV 只有表头）；原因文本含中文括号（不得被转义破坏）；同一行 3 个错误各占一条。

## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| d-1 | 架构 `data-model` 的 `visit` 唯一键为 `(patient_uuid, visit_date, visit_type)`，但 FR-005 要求「同类型同日真实两次就诊」可另建 | design-fix → 已闭合 | 已回写 `V0-ARCH-001#data-model`（加 `seq_no`，唯一索引含 `seq_no`）与 `V0-DETAIL-STORE-001` §9.1/§9.2（DDL 与 `max_seq_no`）；本文件 §9.4 按新口径编写 |
