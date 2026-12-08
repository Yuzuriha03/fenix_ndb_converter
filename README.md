# Fenix NDB Converter (`fenix_ndb_converter`)

将 Fenix `db.s3db`（DFDv2 格式）导航数据库与 NAIP `RTE_SEG.csv` 航路数据一次性转换为 **iFly 737 MAX**（`Supplemental` 增量 + `WPNAVRTE.txt` 合并）与 **TFDi MD-11**（`Nav-Primary` JSON）所需的导航数据格式。本次迁移仅调整输入适配层以兼容 Fenix 2612 DFDv2，iFly 与 TFDi 的输出格式、字段语义、文件布局与导出范围保持完全不变。

本仓库合并了原 `iFly-NDB` 与 `Fenix2TFDINavDataConverter` 两个项目，提供统一的命令行工具、交互式工作流与可复用库目标。

**项目文档导航：** [架构与 DFDv2 映射规范](docs/architecture.md) · [贡献与发版指南](CONTRIBUTING.md) · [更新日志](CHANGELOG.md) · [第三方声明](THIRD_PARTY_NOTICES.md)

## 功能概览

- **单次输入，双机型输出**：只需输入一次 Fenix `db.s3db` 与 NAIP `RTE_SEG.csv`，即可同时或分别转换 iFly 737 MAX 与 TFDi MD-11。
- **自动探测本机模拟器路径**：支持自动识别 MSFS 2020（Microsoft Store / Steam）与 MSFS 2024（Microsoft Store / Steam）下的 iFly 737 MAX 与 TFDi MD-11 数据目录。
- **共享只读数据库与编码基础层**：以只读不可变（`immutable=1`）模式单次顺序全表扫描 Fenix DFDv2 数据库进内存（`db.s3db`，校验 27 张 `tbl_*` 必需数据表），避免无索引 SQLite 查询放大，并共享 GBK/UTF-8 读取、环境路径展开与交互式路径清理逻辑。

## 安装与获取

### 方式一：下载预编译二进制（推荐）

从 [GitHub Releases](https://github.com/Yuzuriha03/fenix_ndb_converter/releases)（或 [GitHub Actions](https://github.com/Yuzuriha03/fenix_ndb_converter/actions/workflows/ci.yml) 最新运行产物）下载对应平台归档与校验文件：

- Windows x64：`fenix_ndb_converter-<tag>-windows-x64.zip`
- Linux x64：`fenix_ndb_converter-<tag>-linux-x64.tar.gz`
- 校验文件：`SHA256SUMS.txt`（Release）或对应 `.sha256` 文件（CI 产物）

建议在解压前核对 SHA-256：

```bash
# Linux
sha256sum -c SHA256SUMS.txt
```

```powershell
# Windows (PowerShell)
Get-FileHash .\fenix_ndb_converter-<tag>-windows-x64.zip -Algorithm SHA256
```

### 方式二：从源码构建

> [!NOTE]
> 编译需要 **Rust 1.88+（推荐使用最新 `stable` 工具链）**。尽管 `Cargo.toml` 当前声明 `rust-version = "1.85"`，但 `src/tfdi/` 中已使用 Rust 1.88 引入的 `if let ... && let ...`（let-chains）语法，CI 亦固定使用 `stable` 工具链构建。

```bash
cargo build --release --locked
```

构建完成后可执行文件位于 `target/release/fenix_ndb_converter`（Windows 为 `target\release\fenix_ndb_converter.exe`）。

## 环境与输入要求

1. **Fenix `db.s3db`（DFDv2 27 表导航数据库）**：须包含全部 27 张 `tbl_*` 表并以 `.s3db` 为扩展名；旧版 2610 `nd.db3`（23 表）不再支持。
2. **NAIP `RTE_SEG.csv`**：支持 GBK 或 UTF-8 编码。不同目标机型所需的 CSV 表头列如下：

| 目标 | 必需列名 |
| :--- | :--- |
| **iFly 737 MAX** | `TXT_DESIG`, `CODE_POINT_START`, `CODE_TYPE_START`, `GEO_LAT_START_ACCURACY`, `GEO_LONG_START_ACCURACY`, `CODE_POINT_END`, `CODE_TYPE_END`, `GEO_LAT_END_ACCURACY`, `GEO_LONG_END_ACCURACY` |
| **TFDi MD-11** | `TXT_DESIG`, `CODE_POINT_START`, `GEO_LAT_START_ACCURACY`, `GEO_LONG_START_ACCURACY`, `CODE_POINT_END`, `GEO_LAT_END_ACCURACY`, `GEO_LONG_END_ACCURACY`, `CODE_DIR` |

> [!TIP]
> 若同时转换双机型（`--target all` / `auto`），请确保 `RTE_SEG.csv` 同时包含上述两套列（即在 iFly 基础列上额外包含 `CODE_DIR`）。仓库内极简测试夹具 [tests/fixtures/RTE_SEG.csv](tests/fixtures/RTE_SEG.csv) 不含 `CODE_DIR` 列，仅用于 iFly 单侧单元测试。

3. **目标目录前置要求**：
   - **iFly 737 MAX**：包含 `Permanent` 子目录的 `navdata` 目录（`--navdata-path` 可直接指向 `navdata` 或其 `Permanent` 子目录）。
   - **TFDi MD-11**：已安装基础航路的 `Nav-Primary` 目录（用于增量合并、参考 ID 复用与 `CODE_DIR` 双向镜像判定；若目录不存在基准 `Airways.json` / `AirwayLegs.json`，需参考 `--tfdi-reference-dir` 或提前就位）。

## 自动探测路径对照表

未通过命令行显式指定路径时，程序会后台并行探测以下默认路径：

| 平台版本 | iFly 737 MAX 探测路径 | TFDi MD-11 探测路径 |
| :--- | :--- | :--- |
| **MSFS 2020 (Microsoft Store)** | 读取 `%LocalAppData%\Packages\Microsoft.FlightSimulator_8wekyb3d8bbwe\LocalCache\UserCfg.opt` 中的 `InstalledPackagesPath`，拼接 `Community\ifly-aircraft-737max8\Data\navdata\Permanent\WPNAVRTE.txt` | `%LocalAppData%\Packages\Microsoft.FlightSimulator_8wekyb3d8bbwe\LocalState\packages\tfdidesign-aircraft-md11\work\Nav-Primary` |
| **MSFS 2020 (Steam)** | 读取 `%AppData%\Microsoft Flight Simulator\UserCfg.opt` 中的 `InstalledPackagesPath`，拼接 `Community\ifly-aircraft-737max8\Data\navdata\Permanent\WPNAVRTE.txt` | `%AppData%\Microsoft Flight Simulator\Packages\tfdidesign-aircraft-md11\work\Nav-Primary` |
| **MSFS 2024 (Microsoft Store)** | `%LocalAppData%\Packages\Microsoft.Limitless_8wekyb3d8bbwe\LocalState\WASM\MSFS2020\ifly-aircraft-737max8\work\navdata\Permanent\WPNAVRTE.txt` | `%LocalAppData%\Packages\Microsoft.Limitless_8wekyb3d8bbwe\LocalState\WASM\MSFS2024\tfdidesign-aircraft-md11\work\Nav-Primary` |
| **MSFS 2024 (Steam)** | `%AppData%\Microsoft Flight Simulator 2024\WASM\MSFS2020\ifly-aircraft-737max8\work\navdata\Permanent\WPNAVRTE.txt` | `%AppData%\Microsoft Flight Simulator 2024\WASM\MSFS2024\tfdidesign-aircraft-md11\work\Nav-Primary` |

## 交互式运行（直接双击或无参数运行）

```bash
fenix_ndb_converter
```

程序会：
1. 后台并行探测本机已安装的 iFly 与 TFDi 目录；
2. 提示输入一次 `db.s3db` 路径（并立即校验 Fenix 27 张 `tbl_*` 表结构）及一次 `RTE_SEG.csv` 路径；
3. 根据探测结果自动决定目标机型（若同时检测到 iFly 与 TFDi，则提示选择全部、仅 iFly 或仅 TFDi；若存在多个 TFDi `Nav-Primary` 目录，可选择序号或全部更新）；
4. 依次完成目标转换。

## 命令行使用

### 1. 转换前校验（iFly 数据集预检）

在发布或安装新 AIRAC 周期后，可先运行只读校验（拒绝混用不同 AIRAC 周期）：

```text
fenix_ndb_converter \
  --db-path /path/to/db.s3db \
  --navdata-path /path/to/navdata/Permanent \
  --validate-only \
  --no-countdown
```

校验内容包括：Fenix 27 张必需 `tbl_*` 表与 `tbl_hdr_header.cycle`、iFly `cycle.json` / `FMC_Ident.txt`、Permanent 必需文件（`AIRPORTS.dat`、`WPNAVAPT.txt`、`WPNAVAID.txt`、`WPNAVFIX.txt`、`WPNAVGLS.txt`、`WPNAVRTE.txt`）与程序目录（`Sid` / `Star` / `Supp`）、CRLF/固定宽度记录以及各类计数。

### 2. 转换指定或全部目标

```text
# 自动探测目标（或根据传入的机型参数自动推断）
fenix_ndb_converter \
  --db-path /path/to/db.s3db \
  --csv-path /path/to/RTE_SEG.csv \
  --no-countdown

# 同时显式指定 iFly 与 TFDi 目录
fenix_ndb_converter \
  --target all \
  --db-path /path/to/db.s3db \
  --csv-path /path/to/RTE_SEG.csv \
  --navdata-path /path/to/ifly/navdata \
  --tfdi-path /path/to/tfdi/Nav-Primary \
  --no-countdown

# 仅转换 TFDi MD-11（支持多个 --tfdi-path）
fenix_ndb_converter \
  --target tfdi \
  --db-path /path/to/db.s3db \
  --rte-seg-path /path/to/RTE_SEG.csv \
  --tfdi-path /path/to/Nav-Primary-2020 \
  --tfdi-path /path/to/Nav-Primary-2024 \
  --no-countdown
```

### 命令行参数说明

**通用参数：**
- `-t, --target <auto|all|ifly|tfdi>`：选择转换目标（默认 `auto`，根据参数或本机探测自动选择）。
- `--db-path <PATH>`：Fenix `db.s3db` 路径。
- `--csv-path <PATH>`（别名 `--rte-seg-path`）：NAIP `RTE_SEG.csv` 路径。
- `--no-countdown`：完成后不等待 10 秒直接退出（适用于脚本/自动化）。

**iFly 737 MAX 专用参数：**
- `--navdata-path <PATH>`（别名 `--ifly-path`）：iFly `navdata` 根目录或其 `Permanent` 子目录。
- `--route-file <PATH>`：显式指定 `Permanent/WPNAVRTE.txt` 路径。
- `--start-terminal-id` / `--end-terminal-id`：指定闭区间 1-based 顺序加载终端程序索引范围（指定结束 ID 时必须同时提供起始 ID）。未指定时，默认处理 `area_code = 'USA'` 之后的 NAIP 增量尾段（即 `rowid > MAX(rowid WHERE area_code = 'USA')`）。
- `--altitude-overrides <PATH>`：可选 UTF-8 高度修正规则文件，在程序文件写入后插入或替换对应段的 `Altitude=`（规则格式详见下方示例）。
- `--skip-layout-update`：跳过 MSFS 2020 `layout.json` / `manifest.json` 更新（MSFS 2024 目标默认自动跳过）。
- `--validate-only`：仅执行 iFly 数据集只读校验，不写入任何文件（不可与 `--target tfdi` 同用）。

**TFDi MD-11 专用参数：**
- `--tfdi-path <DIR>`：显式指定 TFDi `Nav-Primary` 输出目录（可重复传入多个）。
- `--tfdi-reference-dir <DIR>`：指定用于增量 ID 映射与航路镜像参考的基准 `Nav-Primary` 目录。
- `--tfdi-start-terminal-id <ID>`：显式指定 `ProcedureLegs/TermID_*.json` 的起始 Terminal ID。

### `--altitude-overrides` 规则文件格式示例

规则文件使用 UTF-8 编码，空行或以 `#` 开头的行将被忽略，每条规则为三段竖线分隔格式 `相对程序文件|段名|高度`：

```text
# 格式: 相对 Supplemental 的程序文件路径|段头名称(不含中括号)|目标高度
# 支持首级目录大小写不敏感匹配 (SID/STAR/SUPP 会自动映射到 Sid/Star/Supp)
SID/ZWTK.sid|DSC3Z.33.1|6000
Star/ZBAA.app|I01L.ALL.2|3500A
```

> [!CAUTION]
> 出于路径安全限制，文件路径必须为相对于 `Supplemental/` 的相对路径，禁止绝对路径、盘符前缀（`:`）、前导 `/` 或 `\` 及父目录跳转（`..`）；高度值仅允许 ASCII 数字及 `-`、`+`、`.`、`/`、`A`..`Z`。

## 输出文件清单

| 目标机型 | 写入 / 更新的文件与目录 | 说明 |
| :--- | :--- | :--- |
| **iFly 737 MAX** | `Permanent/WPNAVRTE.txt` 与单次备份 `Permanent/WPNAVRTE.txt.ifly-ndb.bak` | 保留原文件头并写入合并航路；仅当 `.bak` 不存在时创建备份 |
| **iFly 737 MAX** | `Supplemental/AIRPORTS.dat`、`WPNAVAPT.txt`、`WPNAVAID.txt`、`WPNAVFIX.txt` | 增量输出固定宽度 ASCII + CRLF 数据；空批次不会覆盖既有非空手工文件 |
| **iFly 737 MAX** | `Supplemental/Sid/*.sid` / `*.sidtrs`、`Supplemental/Star/*.star` / `*.startrs` / `*.app` / `*.apptrs`、`Supplemental/Supp/*.supp` | 增补终端程序、`Speed_Transition` / `Transition_Altitude` / `Transition_Level` 配置及 `FMC_Ident.txt` |
| **iFly 737 MAX** | MSFS 2020 包根目录 `layout.json`、`manifest.json` | 更新包文件清单长度与大小（未传 `--skip-layout-update` 时） |
| **TFDi MD-11** | `Nav-Primary/` 下 11 张主表 JSON：`Airports.json`、`AirportLookup.json`、`Runways.json`、`Ilses.json`、`Navaids.json`、`NavaidLookup.json`、`Waypoints.json`、`WaypointLookup.json`、`Airways.json`、`AirwayLegs.json`、`Terminals.json` | 保留字段顺序并统一规范为 `Longitude`（无 `Longtitude`），增量复用基准 ID 与外键重映射 |
| **TFDi MD-11** | `Nav-Primary/ProcedureLegs/TermID_<ID>.json` | 每个终端程序对应一个 JSON 文件，自动过滤 `ZULS` 特定非标准程序并清理过期文件 |

## 格式与安全性保障

- **iFly 737 MAX**：
  - 保留已安装的 `Permanent` 数据库，在 `Supplemental` 中增量输出；
  - 兼容带修订后缀的 Fenix `tbl_hdr_header.cycle`（例如将 `2612n1` 规范化为 `2612` 写入 iFly 元数据与预检）；
  - 文本输出使用严格 CRLF 行尾、打包 BCD 频率、内嵌 `WMMHR-2025` 地磁偏角与固定宽度字段校验，写入采用同目录原子交换与失败回滚。
- **TFDi MD-11**：
  - 保留 JSON 字段顺序（`serde_json` `preserve_order`），增量复用基准目录既有 ID 并重映射外键；
  - 根据 `RTE_SEG.csv` 的 `CODE_DIR` 与目标目录现有 `Airways.json` / `AirwayLegs.json` 的双向镜像模式生成航路与反向航段；
  - 自动过滤 ZULS 特定非标准终端程序，并清理多余的 `ProcedureLegs/TermID_*.json` 文件。

## 常见报错与排查

| 报错关键词 / 现象 | 常见原因 | 处理方式 |
| :--- | :--- | :--- |
| `不是有效的 s3db 文件` / `缺少表: tbl_*` | 传入了旧版 2610 `nd.db3` 或非 DFDv2 数据库 | 请改用 Fenix 2612 DFDv2 的 `db.s3db` 文件 |
| `AIRAC 周期不一致` / `FMC_Ident.txt 与 AIRAC ... 不一致` | Fenix `tbl_hdr_header.cycle` 与 iFly `Permanent/cycle.json` 或 `FMC_Ident.txt` 周期不匹配 | 升级 iFly Permanent 基线至相同 AIRAC 周期后重试，禁止混用跨周期数据 |
| `required RTE_SEG.csv column missing: CODE_DIR` | 使用了缺少 `CODE_DIR` 列的旧版或极简 CSV（例如 `tests/fixtures/RTE_SEG.csv`） | TFDi 航路构建必须包含 `CODE_DIR`（`X`/`F`/`B`）；若仅转换 iFly 可显式传 `--target ifly` |
| `未找到有效的 iFly / TFDi 目录` | 模拟器安装路径非标准或未曾启动创建 `work` 目录 | 使用 `--navdata-path` / `--route-file` / `--tfdi-path` 显式传入目标路径 |
| `高度修正规则 ... 包含无效文件路径` 或 `无法在 ... 找到段` | `--altitude-overrides` 使用了绝对路径、`..`，或文件/段名与生成的 `Supplemental` 不一致 | 改用相对于 `Supplemental/` 的路径（如 `SID/ZWTK.sid`）并先检查实际生成的程序文件名与 `[段名]` |

## 开发、CI/CD 与目录结构

```text
.github/workflows/
  ci.yml                 # 全流程 Cargo CI 与 Windows/Linux Release 制品打包
  release.yml            # v* 标签触发的双平台校验、归档、SHA256SUMS 与 GitHub Release 发布
docs/
  architecture.md        # 系统架构图、模块职责、DFDv2 字段映射与并发设计说明
src/
  lib.rs                 # 统一库入口（导出 shared / ifly / tfdi）
  main.rs                # 统一 CLI（clap）与交互式分发入口
  shared/                # 共享 SQLite 只读连接、27 表校验与 DFDv2 适配器、MSFS 路径探测、CRLF/GBK IO
  ifly/                  # iFly 737 MAX 航路/终端程序/地磁模型/高度修正/layout.json/校验模块
  tfdi/                  # TFDi MD-11 内存 DfdCatalog 加载、JSON 表导出、航路镜像合并、TerminalLegs 导出模块
tests/
  unified_conversion.rs  # 使用同一份 2612 DFDv2 db.s3db 与 RTE_SEG.csv 的端到端集成测试
CONTRIBUTING.md          # 开发规范、测试要求、CI/CD 与发版流程
```

GitHub Actions 已集成完整 Cargo 构建、检查与发布流程：

- [ci.yml](.github/workflows/ci.yml)：在 `push`（分支）、`pull_request` 与手动触发时，跨 Linux/Windows 运行 `fmt`、`check`、`clippy`、测试（含 `--doc`）、零警告文档构建，并产出经过冒烟测试的 `windows-x64.zip` 与 `linux-x64.tar.gz` Release 构建产物及 `.sha256` 校验文件。
- [release.yml](.github/workflows/release.yml)：在推送 `v*` 标签（或手动触发试构建）时先执行完整 Cargo 验证，随后跨平台打包归档、生成汇总校验文件 `SHA256SUMS.txt` 并自动发布至 GitHub Release。

本地完整验证与构建命令（与 CI 一致）：

```bash
cargo fmt --all -- --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo test --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked
cargo build --release --locked
```

更多开发细则请参见 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [docs/architecture.md](docs/architecture.md)。

## 许可证

本项目采用 **GPL-3.0-only** 许可证，详见 [LICENSE](LICENSE)。第三方组件声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
