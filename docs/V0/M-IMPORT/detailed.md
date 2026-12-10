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

> 本文件的切片清单必须与 `V0-DESIGN-IMPORT-001#slices` **完全一致**；每片的块锚点与树里的
> `detail` 节点、`design.html` 的切片 id 是同一个值（小写）。
>
> **本文件当前只有骨架**：`Implementation Spec` 与 `Quality-Attribute Handling` 待 D4
> 逐片填写。填不满的切片不算完成 —— D4 的出口门禁要求每片含两个子节且每条 `INV-` 有配对 `NEG-`。

## 切片清单 {#slices}

| 切片 | 章节 | 交付什么 |
|:--|:--|:--|| <code>SLICE-IMPORT-01</code> | §9.1 | 读表与表头映射：xlsx 解析、列顺序不敏感、别名表（「手机」/「联系电话」→ 手机号） |
| <code>SLICE-IMPORT-02</code> | §9.2 | 脏数据规范化：全角转半角、去空格、手机号前导 0 与科学计数法还原、四种日期形态统一、性别别名归一 |
| <code>SLICE-IMPORT-03</code> | §9.3 | 行级校验与三向分拣：字段规则 / 引用规则 / 行间规则，输出「合法行 | 错误行 | 冲突行」三个集合 |
| <code>SLICE-IMPORT-04</code> | §9.4 | 幂等与冲突人工确认：业务键（病人唯一键 + 就诊日期 + 就诊类型）比对、三分支（跳过 / 覆盖 / 另建）、全局「覆盖更新」开关（默认关） |
| <code>SLICE-IMPORT-05</code> | §9.5 | 预览确认与整批单事务提交：预览表、确认后<strong>只把合法行</strong>装进一次事务写入（patient upsert → visit → 交给 M-SCHEDULE 生成 task） |
| <code>SLICE-IMPORT-06</code> | §9.6 | 错误回执：行号 / 列名 / 原始值 / 失败原因四要素，可导出 CSV |

### 9.1 SLICE-IMPORT-01 — 读表与表头映射：xlsx 解析、列顺序不敏感、别名表（「手机」/「联系电话」→ 手机号） {#slice-import-01}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-01-1` 与其配对 `NEG-slice-import-01-1`、`RED` 命令、边界。）

### 9.2 SLICE-IMPORT-02 — 脏数据规范化：全角转半角、去空格、手机号前导 0 与科学计数法还原、四种日期形态统一、性别别名归一 {#slice-import-02}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-02-1` 与其配对 `NEG-slice-import-02-1`、`RED` 命令、边界。）

### 9.3 SLICE-IMPORT-03 — 行级校验与三向分拣：字段规则 / 引用规则 / 行间规则，输出「合法行 | 错误行 | 冲突行」三个集合 {#slice-import-03}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-03-1` 与其配对 `NEG-slice-import-03-1`、`RED` 命令、边界。）

### 9.4 SLICE-IMPORT-04 — 幂等与冲突人工确认：业务键（病人唯一键 + 就诊日期 + 就诊类型）比对、三分支（跳过 / 覆盖 / 另建）、全局「覆盖更新」开关（默认关） {#slice-import-04}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-04-1` 与其配对 `NEG-slice-import-04-1`、`RED` 命令、边界。）

### 9.5 SLICE-IMPORT-05 — 预览确认与整批单事务提交：预览表、确认后<strong>只把合法行</strong>装进一次事务写入（patient upsert → visit → 交给 M-SCHEDULE 生成 task） {#slice-import-05}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-05-1` 与其配对 `NEG-slice-import-05-1`、`RED` 命令、边界。）

### 9.6 SLICE-IMPORT-06 — 错误回执：行号 / 列名 / 原始值 / 失败原因四要素，可导出 CSV {#slice-import-06}

#### Implementation Spec

（待 D4 填写：算法步 / 接口 / 数据结构，写到没参与讨论的人能照着实现。）

#### Quality-Attribute Handling

（待 D4 填写：`INV-slice-import-06-1` 与其配对 `NEG-slice-import-06-1`、`RED` 命令、边界。）
## 偏差登记 {#deviation}

| # | 偏差 | 裁决 | 去向 |
|:--|:--|:--|:--|
| — | 尚无偏差 | — | — |
