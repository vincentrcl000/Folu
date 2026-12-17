# Folu · 医生回访系统

给消化内科医生的一台**装完即用、离线可用**的单机桌面程序：把「门诊 / 内镜患者名单 → 该在什么时候回访谁 → 回访完登记结果 → 自动排下一个复查节点」这条链，从 Excel 手工台账里接过来。

- 不是诊所管理软件（不做收费、处方、药品、库存）
- 不是医院随访平台（不做多科室、多角色、HIS 对接）
- 不是患者端 App（医生一个人用，患者不装任何东西）

技术栈：**Tauri 2 + Vue 3 + TypeScript + Rust + SQLite**。数据全部落在本机一个 SQLite 文件里，不需要账号、服务器或联网。

---

## 功能

| 编号 | 能力 | 说明 |
|:--|:--|:--|
| FR-001 | 患者档案 | 病人号（第一身份键）→ 手机号 → 姓名+出生日期 三级唯一键 |
| FR-002 | 就诊事件 | 就诊日期 / 类型、门诊号、报告时间、报告结论、诊断、内镜、病理、Hp、治疗 |
| FR-003 | 随访模板 | 模板 + 节点（间隔天数为唯一真值源） |
| FR-004 | 任务生成 | 一次就诊按模板生成任务；到期日 = 基准日 + 间隔天数 |
| FR-005 | 名单导入 | 读 xlsx / xls / csv；列顺序不敏感；合并单元格向下填充；重导幂等 |
| FR-006 | 脏数据规范化 | 手机号 8 种写法、日期 5 种写法、Excel 序列号、全角字符 |
| FR-007 | 待回访列表 | 一条时间线（逾期在上 / 今日居中 / 未来在下），老虎机式滚动吸附，默认定位今日 |
| FR-008 | 到期提醒 | 应用内汇总 + 角标；静音 / 稍后落盘，重启仍生效 |
| FR-009 | 回访登记 | 回访时间 + 回访反馈（主字段）；接通状态决定分支；下次回访时间（日历 / 数字+单位） |
| FR-010 | 下一周期推算 | 按计划 / 按实际两种基准；改期留痕；显式下次回访时间优先 |
| FR-011 | 结束随访 | 不再生成后继任务 |
| FR-012 | 患者时间线 | 患者信息（病人号 / 门诊号 / 电话 / 报告时间 / 报告结论）+ 按就诊链分组的病历 |
| FR-013 | 检索与筛选 | 条件全为 AND（越筛越少）；服务端分页；患者名单显示病人号 / 门诊号 / 报告时间 / 报告结论 |
| FR-014 | 备份与还原 | AES-256-GCM 加密 + Argon2 派生密钥；篡改任意 1 字节即拒绝还原 |
| FR-015 | 导出回访结果 | xlsx / csv（CSV 带 UTF-8 BOM）；前 8 列与医生真实登记表逐字一致 |
| FR-016 | 统计 | 月度应访 / 已访 / 未访 / 失访 / 接通率；月边界按日历月 |

---

## 目录结构

```
src/                 Vue 3 前端（视图、IPC 契约、设计系统）
  views/             TaskListView（待回访列表）、ImportView、StatsView、SearchView、SettingsView、PatientTimeline
  components/        Modal.vue（独立弹窗）
  api.ts             与 Rust 命令层一一对应的 IPC 契约
src-tauri/           Tauri 2 外壳 + Rust 领域层 / 存储层
  src/domain/        排期推算、导入校验与规范化、回访编排、统计口径（不发 SQL）
  src/store/         SQLite 访问、迁移、事务、备份（唯一允许 SQL 的层）
  src/commands.rs    用例层（CLI 与桌面外壳共用同一份实现）
  src/bin/folu.rs    命令行入口（harness 驱动用）
  src/main.rs        Tauri 桌面入口
  tests/             集成用例（INV / NEG 成对）
.he/harness/         端到端验证台（案例 + 运行器 + 负向对照）
docs/V0/             产品文档：定位 / 需求规格 / 架构 / 模块设计 / 详细设计 / 实施台账
.github/workflows/   GitHub Actions（自动打 Windows 安装包）
```

---

## 快速开始

前置：Node.js 20+、Rust stable、Tauri 2 的系统依赖（Windows 需 WebView2，macOS 需 Xcode CLT）。

```bash
npm install          # 安装前端依赖
npm run tauri dev    # 开发模式（Vite + Tauri 桌面窗口）
npm run build        # 仅前端构建（含 vue-tsc 类型检查）
npm run tauri build  # 打安装包（Windows: .msi + NSIS .exe；macOS: .app）
```

### 测试与验证

```bash
cd src-tauri && cargo test              # 247 个 Rust 用例（单元 + 集成，INV/NEG 成对）
python3 .he/harness/scripts/harness.py run all   # 11 个端到端案例
python3 .he/harness/scripts/negative_control.py  # 负向对照：改坏 → 翻红 → 还原 → 复绿
```

### 项目文档

文档索引：[`docs/README.html`](docs/README.html)（按产品版本分目录，当前 `V0/`）。
产品定位、需求规格、架构、模块设计、详细设计与实施台账都在 [`docs/V0/`](docs/V0/index.html) 里。

---

## 数据与备份

数据库文件位于用户数据目录（按平台解析，不落临时目录）：

| 平台 | 路径 |
|:--|:--|
| Windows | `%LOCALAPPDATA%\Folu\folu.sqlite3` |
| macOS | `~/Library/Application Support/Folu/folu.sqlite3` |
| Linux | `$XDG_DATA_HOME/Folu/folu.sqlite3`（缺省 `~/.local/share/Folu/`） |

- 备份文件默认加密（AES-256-GCM），不知道口令读不出患者姓名；文件被改动任意 1 字节即拒绝还原。
- 界面提供「清空全部数据」，需二次确认。
- 数据库只存本机，不上传任何服务器。

---

## 持续集成（Windows 安装包）

[`.github/workflows/windows-build.yml`](.github/workflows/windows-build.yml) 在 `windows-latest` 上自动构建：

- **触发**：push 到 `main`、push `v*` tag、PR 到 `main`、Actions 页面手动运行
- **步骤**：`npm ci` → `npm run build`（含类型检查）→ `cargo test` → `npm run tauri build`
- **产物**：Artifact `folu-windows`（`bundle/msi/*.msi` + `bundle/nsis/*.exe`）
- **发版**：push `v*` tag 时自动创建 GitHub Release 并附上两个安装包

```bash
git tag v0.1.0 && git push origin v0.1.0   # 打 tag 即发版
```

---

## 平台说明

- **主平台 Windows 10 x64 及以上**；同一份代码也可在 macOS / Linux 构建。
- SQLite 通过 `libsqlite3-sys` 的 `bundled` 特性静态编译，Windows 上不依赖系统 libsqlite3。
- 窗口启动默认最大化。
