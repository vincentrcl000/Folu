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

> 本文件的切片清单必须与 `V0-DESIGN-REPORT-001#slices` **完全一致**。
>
> 本模块**全为只读**：不写任何业务表。这一条不是纪律而是判据（§9.5 的静态检查）。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|
| <code>SLICE-REPORT-01</code> | §9.1 | 检索与筛选的组合语义 |
| <code>SLICE-REPORT-02</code> | §9.2 | 回访结果导出 + 待访清单 + CSV BOM |
| <code>SLICE-REPORT-03</code> | §9.3 | 统计口径的唯一实现与跨月边界 |
| <code>SLICE-REPORT-04</code> | §9.4 | 界面：检索表单、统计视图、下钻与口径说明 |
| <code>SLICE-REPORT-05</code> | §9.5 | 只读边界与性能下限 |

### 9.1 SLICE-REPORT-01 — 检索与筛选 {#slice-report-01}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/query.rs`）

```rust
/// 所有条件都是 AND。**没有 OR 组**：V0 的检索是「越筛越少」，
/// 一旦引入 OR，医生就无法预测结果集，只能靠肉眼核对。
pub struct Filter {
    pub name_like: Option<String>,
    pub phone_like: Option<String>,
    pub diagnosis_like: Option<String>,
    pub status: Option<TaskStatus>,
    pub due_from: Option<NaiveDate>,
    pub due_to: Option<NaiveDate>,
    /// 回访日期区间。`visited` 卡片按 `record.contact_date` 计数，
    /// 下钻就必须按同一列过滤 —— 否则「卡片 12 条、明细 9 条」，
    /// 医生会以为系统算错了（见 §9.4 下钻口径）。
    pub contact_from: Option<NaiveDate>,
    pub contact_to: Option<NaiveDate>,
}

pub struct Page { pub rows: Vec<PatientRow>, pub total: usize,
                  pub offset: usize, pub limit: usize }
```

**接口**

```rust
pub fn search(f: &Filter, page: (usize, usize), q: &dyn SearchQuery) -> Page;
/// 与 search 共用同一 WHERE 构造，只换 SELECT 列表与分页。
pub fn count(f: &Filter, q: &dyn SearchQuery) -> usize;
```

**算法步**

1. `build_where(f)` 是**唯一**的 WHERE 构造点：按非空字段依次追加
   `name LIKE '%'||?||'%'`、`phone LIKE ?||'%'`、`diagnosis LIKE '%'||?||'%'`、
   `task.status = ?`、`task.due_date >= ?`、`task.due_date <= ?`，全部以 `AND` 连接。
2. `search` 与 `count` 都调用 `build_where` —— 否则「总数」与「列表」会各算一套。
3. LIKE 的模糊串在**这一层**拼（`%` 在参数里，不拼进 SQL 文本）：避免注入，也避免
   `%` 被当成通配符以外的语义。
4. 分页用 `LIMIT ? OFFSET ?`；`total` 来自 `count`，界面据此显示「共 N 条」。
5. 一律带 `deleted_at IS NULL`（由 M-STORE 的 `LIVE` 常量提供）。

**为什么条件全是 AND**：`FR-013` 的判据是「按姓名 / 手机号 / 诊断 / 随访状态等组合查询」。
组合的子集关系只有 AND 才能保证单调：加一个条件，结果只减不增。OR 会让「加条件后结果变多」，
医生就再也不敢用筛选了。

#### Quality-Attribute Handling

- **INV-SLICE-REPORT-01-1**：任意两个条件的组合结果 == 两个单条件结果的交集。
- **NEG-SLICE-REPORT-01-1**：把某个条件从 `AND` 改成 `OR` 后，交集断言必须报红（结果会变大）。
- **INV-SLICE-REPORT-01-2**：`count(f)` 恒等于 `search(f, (0, usize::MAX))` 的行数。
- **NEG-SLICE-REPORT-01-2**：让 `count` 忽略 `status` 条件后，带状态筛选时两者必须不等，断言报红。
- **INV-SLICE-REPORT-01-3**：空 `Filter` 的结果数等于该库未软删的 patient 数。
- **NEG-SLICE-REPORT-01-3**：在 `build_where` 里恒加一个不存在的条件后，空 Filter 会返回 0 行，断言报红。
- **RED**：`cargo test --test report_query` 的 `conditions_are_intersective` 先红。
- **边界**：`name_like` 含 `%` 与 `_`（按字面匹配，需转义）；`due_from > due_to`（返回空，不报错）；`limit = 0`（返回空页但 `total` 仍正确）。

### 9.2 SLICE-REPORT-02 — 导出 {#slice-report-02}

#### Implementation Spec

**接口**（`src-tauri/src/domain/export.rs`）

```rust
pub enum Format { Xlsx, Csv }

pub struct ExportRequest {
    pub filter: Filter,          // 复用 §9.1 的过滤器
    pub format: Format,
    pub out: PathBuf,
}

pub fn export_records(req: &ExportRequest, q: &dyn SearchQuery) -> Result<usize, ExportError>;
/// 待访清单是独立文件，只含未访任务。
pub fn export_pending(req: &ExportRequest, q: &dyn SearchQuery) -> Result<usize, ExportError>;
```

**列定义（固定顺序，逐字比对）**

回访结果导出（**前 8 列与医生真表的列名、顺序逐字一致**，其后是原有结构化列）：

```
姓名, 报告时间, 病人号, 门诊号, 电话号码, 回访时间, 回访反馈, 报告结论,
性别, 出生日期, 病历号, 就诊日期, 就诊类型, 回访方式, 接通状态, 症状, 用药依从, 需复诊,
是否查Hp, Hp结果, 是否病检, 病检结果
```

待访清单导出：

```
姓名, 电话号码, 病人号, 门诊号, 报告时间, 报告结论, 到期日, 逾期天数, 模板, 节点序号, 随访类型
```

> **为什么前 8 列要逐字一致**：医生拿到导出文件后会直接跟自己的登记表对列。
> 列名一变（比如把「电话号码」写成「手机号」），这份表就不能再直接替换旧表。

**算法步**

1. 列名与顺序来自**常量数组** `RECORD_COLUMNS` / `PENDING_COLUMNS`，无第二处定义。
2. 回访结果：`filter` 走 §9.1 的 `build_where`，行集合与界面当前筛选一致。
3. 待访清单：追加 `status = 'pending'` 条件（与 `filter` 是 AND 关系）。
4. `Format::Csv`：首三字节写 UTF-8 BOM（`EF BB BF`），`CRLF` 行尾，含 `,`/`"`/换行的字段双引号包裹并转义。
5. `Format::Xlsx`：用 `rust_xlsxwriter`，首行冻结、日期列设为日期格式（否则 Excel 显示成序列号）。
6. 返回写入行数，供界面回显「已导出 N 行」。

#### Quality-Attribute Handling

- **INV-SLICE-REPORT-02-1**：导出文件表头与 `RECORD_COLUMNS` 逐字相等（含全角逗号位置）。
- **NEG-SLICE-REPORT-02-1**：把某一列改名后，逐字比对必须报红 —— 否则「列固定」不可证伪。
- **INV-SLICE-REPORT-02-2**：导出数据行数 == 该 `filter` 的 `count`；随机抽 5 行，字段值与界面显示一致。
- **NEG-SLICE-REPORT-02-2**：导出时漏掉 `deleted_at IS NULL` 后，行数会多于 `count`，断言报红。
- **INV-SLICE-REPORT-02-3**：`export_pending` 的输出**只含** `pending` 任务，且是独立文件。
- **NEG-SLICE-REPORT-02-3**：把待访清单混进回访结果同一文件后，该文件里会出现 `status=done` 的行，断言报红。
- **INV-SLICE-REPORT-02-4**：`Format::Csv` 输出的前三字节为 `EF BB BF`，用 Excel 打开中文不乱码。
- **NEG-SLICE-REPORT-02-4**：去掉 BOM 后，BOM 断言报红（并附「Excel 打开乱码」的人工复核记录）。
- **RED**：`cargo test --test report_export` 的 `csv_starts_with_bom` 先红。
- **边界**：零行结果（只有表头，仍写出文件）；姓名含逗号与引号；日期列在 xlsx 里是日期格式而非数字；导出路径无写权限（返回明确错误）。

### 9.3 SLICE-REPORT-03 — 统计口径 {#slice-report-03}

#### Implementation Spec

**数据结构**（`src-tauri/src/domain/stats.rs`）

```rust
pub struct MonthStats {
    pub due: usize,          // 本月应交访（本月内 due_date 的 pending+done 任务）
    pub visited: usize,      // 本月已访（本月内 contact_date 且 connect=connected 的记录）
    pub not_visited: usize,  // 应访但未访（due 在月内且仍 pending）
    pub lost: usize,         // 失访（due 在月内且已过期仍未访）
    pub connect_rate: f64,   // visited / (visited + unreachable + wrong_number + refused)
}

pub struct Distribution { pub by_template: Vec<(String, usize)>,
                          pub by_connect: Vec<(ConnectStatus, usize)>,
                          pub by_symptom: Vec<(String, usize)> }

pub fn month_stats(year: i32, month: u32, q: &dyn StatsQuery) -> MonthStats;
pub fn distribution(year: i32, month: u32, q: &dyn StatsQuery) -> Distribution;
```

**口径常量（唯一来源）**

```rust
/// 「失访」= 到期日在月内、当前仍 pending、且 due_date < today。
const LOST_RULE: &str = "due_in_month AND status='pending' AND due_date < today";
```

**算法步 — 月边界（跨月判据）**

1. `month_range(y, m)` → `(first_day, last_day)`：
   `first = y-m-01`；`last = first + 1 month - 1 day`（用 `chrono` 的月份运算，不是 `+30 天`）。
2. 所有查询一律用**闭区间** `[first, last]`，**不含**次月 1 日。
3. 月视图之间互斥：1 月 31 日只属 1 月，2 月 1 日只属 2 月。

**算法步 — `month_stats`**

1. `due` = `count(task where due_date ∈ range)`（含 done 与 pending，不含 cancelled）。
2. `visited` = `count(record where contact_date ∈ range AND connect_status='connected')`。
3. `not_visited` = `count(task where due_date ∈ range AND status='pending')`。
4. `lost` = `count(task where due_date ∈ range AND status='pending' AND due_date < today)`。
5. `connect_rate` = `visited / (visited + 未接通 + 号码错误 + 拒访)`，分母为 0 时返回 0.0（不返回 NaN）。

**算法步 — `distribution`**

按 `template_name`、`connect_status`、`symptom` 三个维度分组计数；分组键来自已有列，不另建标签表。

**为什么 `not_visited` 与 `lost` 是两个数**：前者是「本月还没到期的 + 已逾期的」，
后者只是「已逾期且没访」。合并成一个数会让医生把「还没到日子」误读成「漏了」。

#### Quality-Attribute Handling

- **INV-SLICE-REPORT-03-1**：手工构造 20 条样本（跨两个月、含接通/未接通/拒访/待访/已完成）后，`month_stats` 的五个字段与手算值逐项相等。
- **NEG-SLICE-REPORT-03-1**：把「未接通」错算进 `visited` 后，`connect_rate` 与 `visited` 都必须偏离手算值，断言报红。
- **INV-SLICE-REPORT-03-2**：1 月 31 日 1 条 + 2 月 1 日 1 条时，1 月 `due == 1`、2 月 `due == 1`，两月之和 == 2（不重不漏）。
- **NEG-SLICE-REPORT-03-2**：把 `month_range` 实现成 `first + 30 天` 后，某些月份会跨进次月，两月之和变成 3 或 1，断言报红。
- **INV-SLICE-REPORT-03-3**：口径常量 `LOST_RULE` 在源码中**只出现一次**（grep 断言）。
- **NEG-SLICE-REPORT-03-3**：在 `distribution` 里再内联一遍失访判定后，grep 命中数变成 2，断言报红。
- **INV-SLICE-REPORT-03-4**：分母为 0 时 `connect_rate` 为 `0.0` 而非 `NaN`。
- **NEG-SLICE-REPORT-03-4**：直接做除法后，空月会得到 `NaN`，断言报红（`NaN` 会让整个统计表渲染成空白）。
- **RED**：`cargo test --test report_stats` 的 `month_boundary_not_double_counted` 先红。
- **边界**：2 月（28/29 天）；闰年 2 月 29 日；当月无任何记录（全 0，不报错）；跨年 12 月→1 月。

### 9.4 SLICE-REPORT-04 — 检索与统计界面 {#slice-report-04}

#### Implementation Spec

**组件**（`src/views/`）

```text
SearchView.vue
  ├─ FilterBar.vue        绑定 domain::Filter 的六个字段
  ├─ ResultTable.vue      虚拟滚动，列与 RECORD_COLUMNS 同源
  └─ ExportMenu.vue       调 export_records / export_pending
StatsView.vue
  ├─ MonthPicker.vue
  ├─ StatCards.vue        五个数字 + 下钻入口
  ├─ DistTable.vue        三个分布
  └─ CaliberNote.vue      口径说明（与 stats.rs 常量同源）
```

**算法步 — 下钻**

1. `StatCards` 的每个数字都是可点击的，点击时把**该数字的口径**翻译成一个 `Filter`：
   - `visited` → `{ contact_from: first, contact_to: last }`（按**回访日期**，与卡片同列）
   - `not_visited` → `{ status: Some(Pending), due_from: first, due_to: last }`
   - `lost` → `{ status: Some(Pending), due_from: first, due_to: today - 1 }`

   > **为什么 `visited` 用 `contact_*` 而不是 `due_*`**：卡片的口径是「本月**回访了**多少」，
   > 记在 `record.contact_date` 上。若下钻改按 `due_date` 过滤，一次「上月到期、本月才访」
   > 的记录会被卡片计入却不在明细里 —— 数字与明细从此对不上，而两者都「没错」。
   > 口径必须同一列，这是 §9.3 常量与 §9.4 下钻之间的硬约束。
2. 下钻打开的是 `SearchView` 并预填该 `Filter` —— **不另写一套查询**。
   于是「数字」与「明细条数」来自同一个 `count`，不可能不一致。

**算法步 — 检索页的分页（FR-013）**

1. **打开页面即加载**：`SearchView` 挂载时以空 `Filter` 调 `search_page`，直接得到全部患者。
   不要求先点「检索」。
2. **服务端分页**：`search_page(filter, offset, limit)` 返回 `{ rows, total }` ——
   `rows` 是当前页，`total` 是全量计数（`query::count` 与 `query::search` 共用 `build_where`，
   所以「共 X 人」与筛后条数必然一致）。
3. **每页条数随窗口高度自适应**：
   `pageSize = clamp(floor((窗口内容区高度 − 固定占用) / 行高), min 5, max 100)`。
   固定占用 = 页头 + 筛选表单 + 表头 + 分页栏 + 页边距（约 430px）；行高取 40px。
   窗口 `resize` 后重算；当前页不重置，但夹到新的页数范围内。
4. **页脚（右下角）**：`共 X 人` · `上一页` · 页码（`1 … 4 5 6 … 99`，当前页高亮）· `下一页`。
   点页码直接 `goto(page)`。首/末页时上一页/下一页置灰。
5. **筛选变化**：回到第 1 页再查 —— 否则在筛选后停在「第 5 页」会看到空表。
6. **行内操作**：点行打开该患者的**病历弹窗**（FR-012：患者信息 + 病历两部分一起显示），与分页互不影响。
7. **患者名单的列**：姓名 · 病人号 · 门诊号 · 报告时间 · 报告结论（缩略：`text-overflow: ellipsis`，`title` 悬停看全文）· 病历 →。
   **不显示手机号**（手机号只作筛选条件）。报告时间 / 报告结论取该患者**最近一次就诊**的那份报告
   （与病历弹窗的 `patient_info` 同源：`ORDER BY visit_date DESC, seq_no DESC LIMIT 1`）。
   `SearchPageDto.rows` 是 `SearchRowDto { patient_uuid, name, patient_no, outpatient_no, report_date, report_conclusion }` —— **不含 phone**。
   **列宽**：`table-layout: fixed`。标识列按内容宽度给死（姓名 92px / 病人号 104px / 门诊号 92px / 报告时间 100px / 病历→ 88px），
   **报告结论占剩余全部宽度**（不设 `max-width`，`width: 100%` 单行缩略）。窗口变宽时多出来的空间只给报告结论 ——
   它是这一列里唯一会长到几十字的字段，标识列再宽也用不上。

**算法步 — 口径说明**

`CaliberNote` 的文案由 `stats.rs` 导出的 `caliber_text()` 生成，不在模板里写死中文。
改了口径常量，界面文案跟着变；反过来，文案与代码不会各自漂移。

#### Quality-Attribute Handling

- **INV-SLICE-REPORT-04-1**：`StatCards` 显示的每个数字等于对应的 `month_stats` 字段值（同一数据源两路取值比对）。
- **NEG-SLICE-REPORT-04-1**：让界面自己算一遍 `visited` 后，两路取值必须不等（例如时间边界处理不同），断言报红。
- **INV-SLICE-REPORT-04-2**：任取 3 个指标下钻，明细行数等于该指标的值。
- **NEG-SLICE-REPORT-04-2**：下钻时漏掉 `status` 条件后，`lost` 的明细会多于数字，断言报红。
- **INV-SLICE-REPORT-04-5**：`visited` 卡片数字与它的下钻明细行数相等，即使存在「上月到期、本月回访」的记录。
- **NEG-SLICE-REPORT-04-5**：把 `visited` 的下钻改成按 `due_from/due_to` 过滤后，该记录会被卡片计入而明细缺失，断言报红。
- **INV-SLICE-REPORT-04-6**：空 `Filter` 第一次调用 `search_page` 的 `total` 等于库中未软删患者数；`rows` 长度等于 `min(pageSize, total)`。
- **NEG-SLICE-REPORT-04-6**：把 `search_page` 改成「先把全量拉出来再前端切片」后，第二页的行在数据库里不存在对应偏移（用 `LIMIT 0 OFFSET n` 直查对照），断言报红。
- **INV-SLICE-REPORT-04-8**：`search_page` 的每行含 `patient_no` / `outpatient_no` / `report_date` / `report_conclusion`；报告字段等于该患者最近一次就诊的值；行结构里**没有 phone**。
- **NEG-SLICE-REPORT-04-8**：把 `report_date` 改成取「任意一次就诊」后，有两次就诊且报告不同的患者会取到旧报告，断言报红。
- **INV-SLICE-REPORT-04-7**：点任一页码 `p` 得到的行与 `query::search(filter, (p-1)*pageSize, pageSize)` 逐条相等，且 `total` 不变。
- **NEG-SLICE-REPORT-04-7**：翻页时把 `offset` 写成 `p*pageSize`（差一页）后，第 1 页会跳过首行，断言报红。
- **INV-SLICE-REPORT-04-3**：`CaliberNote` 的文本包含 `LOST_RULE` 的人读翻译，且改动 `LOST_RULE` 后文本随之变化。
- **NEG-SLICE-REPORT-04-3**：把口径说明写死在 `.vue` 模板里后，改常量文本不变，断言报红。
- **RED**：`cargo test --test report_ui`（或前端 `vitest`）的 `drilldown_count_matches_card` 先红；分页的 `search_page` 用例在实现前先红。
- **边界**：空月份的卡片为 0 且仍可点击（下钻得空列表，不崩）；筛选条件极多时 `FilterBar` 仍可清空一键复位；表格列宽在窄屏下可横向滚动。

### 9.5 SLICE-REPORT-05 — 只读边界与性能下限 {#slice-report-05}

#### Implementation Spec

**只读边界：静态检查**

```rust
// tests/readonly_guard.rs
const WRITE_KEYWORDS: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];

#[test]
fn report_module_has_no_write_sql() {
    for src in glob("src-tauri/src/domain/{query,export,stats}.rs") {
        let text = read(src).to_uppercase();
        for kw in WRITE_KEYWORDS {
            assert!(!text.contains(kw), "{src} 含 {kw}：M-REPORT 必须只读");
        }
    }
}
```

**性能下限（NFR-005）**

| 场景 | 数据量 | 阈值 |
|:--|:--|:--|
| 检索（三条件 AND，取前 50） | 2000 患者 / 5000 任务 | ≤ 300 ms |
| 月统计（五个字段 + 三个分布） | 同上 | ≤ 500 ms |
| 导出 5000 行 xlsx | 同上 | ≤ 5 s |

**算法步 — 基准用例**

1. 用固定种子生成 2000/5000 的 fixture 库（脚本 `harness/scripts/gen_fixture.py`，同一种子结果可复现）。
2. 用 `criterion` 或简单的 `Instant::now()` 循环 5 次取中位数，**记录实测值**到用例输出。
3. 断言中位数 ≤ 阈值；超出即红，并打印实测值以便判断是「设计问题」还是「机器慢」。
4. **自证能红**：把阈值临时改成 1 ms，同一用例必须红 —— 否则无法排除「用例其实没在测时间」。

**索引依据**：`ix_task_status_due (status, due_date)` 支撑三个桶查询与月统计的
`due_date ∈ range`；`ux_patient_phone` 与 `ux_patient_name_birth` 支撑按手机号/姓名检索。
若实测不达标，先看执行计划（`EXPLAIN QUERY PLAN`）是否走了索引，再谈改设计。

#### Quality-Attribute Handling

- **INV-SLICE-REPORT-05-1**：`query.rs` / `export.rs` / `stats.rs` 三个文件不含 `INSERT` / `UPDATE` / `DELETE` 关键字。
- **NEG-SLICE-REPORT-05-1**：在 `stats.rs` 里加一句 `UPDATE local_reminder_state ...` 的注释，静态检查必须报红 —— 证明检查真的在读文件。
- **INV-SLICE-REPORT-05-2**：检索中位数 ≤ 300 ms、月统计中位数 ≤ 500 ms（2000/5000 数据量）。
- **NEG-SLICE-REPORT-05-2**：把阈值改成 1 ms 后，同一用例必须红，并在输出里带上实测中位数。
- **INV-SLICE-REPORT-05-3**：fixture 用固定种子生成，两次生成的库计数与校验和一致。
- **NEG-SLICE-REPORT-05-3**：把种子改成时间戳后，两次生成的校验和不同，断言报红 —— 否则「性能对比」不可复跑。
- **RED**：`cargo test --test report_readonly -- --nocapture` 的 `no_write_sql` 先红（文件未建时直接失败）。
- **边界**：空库下的性能（不得因 0 行而误判为快）；极端筛选用**空 `Filter`**（命中全部 2000 行）测，不要用 `name_like = "%"` —— 该值按字面转义后只匹配真含 `%` 的姓名，测不到全表扫描。

## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
