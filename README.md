# Fenix NDB Converter (`fenix_ndb_converter`)

将 Fenix `db.s3db`（DFDv2 格式）导航数据库与 NAIP `RTE_SEG.csv` 航路数据一次性转换为 **iFly 737 MAX**（`Supplemental` 增量 + `WPNAVRTE.txt` 合并）与 **TFDi MD-11**（`Nav-Primary` JSON）所需的导航数据格式（仅输入端适配 Fenix 2612 DFDv2，iFly 与 TFDi 输出格式、字段语义与导出范围保持完全不变）。

本仓库合并了原 `iFly-NDB` 与 `Fenix2TFDINavDataConverter` 两个项目，提供统一的命令行工具、交互式工作流与可复用库目标。

## 功能概览

- **单次输入，双机型输出**：只需输入一次 Fenix `db.s3db` 与 NAIP `RTE_SEG.csv`，即可同时或分别转换 iFly 737 MAX 与 TFDi MD-11。
- **自动探测本机模拟器路径**：支持自动识别 MSFS 2020（Microsoft Store / Steam）与 MSFS 2024（Microsoft Store / Steam）下的 iFly 737 MAX 与 TFDi MD-11 数据目录。
- **共享只读数据库与编码基础层**：统一以只读不可变（`immutable=1`）方式单次顺序扫描 Fenix DFDv2 SQLite 数据库进内存（`db.s3db`，校验 27 张 `tbl_*` 必需数据表），并共享 GBK CSV 解码、环境路径展开与交互式路径清理逻辑。

## 环境与输入要求

- Rust 1.85 或更高版本（仅从源码构建时需要）
- Fenix `db.s3db`（DFDv2 27 表导航数据库）
- NAIP `RTE_SEG.csv`（需包含起止点坐标、类型及 `CODE_DIR` 列）
- **转换 iFly 737 MAX 时**：包含 `Permanent` 子目录的 iFly `navdata` 目录（`--navdata-path` 可直接指向 `navdata` 或其 `Permanent` 子目录）
- **转换 TFDi MD-11 时**：包含现有 `Airways.json` 与 `AirwayLegs.json` 的 TFDi `Nav-Primary` 目录

## 交互式运行（直接双击或无参数运行）

```bash
fenix_ndb_converter
```

程序会：
1. 后台并行探测本机已安装的 iFly 与 TFDi 目录；
2. 提示输入一次 `db.s3db` 路径（并立即验证 Fenix 27 张 `tbl_*` 表结构）及一次 `RTE_SEG.csv` 路径；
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

校验内容包括：Fenix 27 张必需 `tbl_*` 表与 `tbl_hdr_header.cycle`、iFly `cycle.json` / `FMC_Ident.txt`、Permanent 必需文件与程序目录、CRLF/固定宽度记录以及机场/跑道/导航台/航路点/程序计数。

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
- `--altitude-overrides <PATH>`：可选 UTF-8 高度修正规则文件，每行格式为 `相对程序文件|段名|高度`（如 `SID/ZWTK.sid|DSC3Z.33.1|6000`），在程序文件写入后插入或替换对应段的 `Altitude=`。
- `--skip-layout-update`：跳过 MSFS 2020 `layout.json` / `manifest.json` 更新。
- `--validate-only`：仅执行 iFly 数据集只读校验，不写入任何文件。

**TFDi MD-11 专用参数：**
- `--tfdi-path <DIR>`：显式指定 TFDi `Nav-Primary` 输出目录（可重复传入多个）。
- `--tfdi-reference-dir <DIR>`：指定用于增量 ID 映射与航路镜像参考的基准 `Nav-Primary` 目录。
- `--tfdi-start-terminal-id <ID>`：显式指定 `ProcedureLegs/TermID_*.json` 的起始 Terminal ID。

## 格式与安全性保障

- **iFly 737 MAX**：
  - 保留已安装的 `Permanent` 数据库，在 `Supplemental` 中增量输出机场、跑道、导航台、航路点与 SID/STAR/APP 及其过渡程序；
  - 兼容带修订后缀的 Fenix `tbl_hdr_header.cycle`（例如将 `2612n1` 规范化为 `2612` 写入 iFly 元数据与预检）；
  - NAIP 航路合并写入 `Permanent/WPNAVRTE.txt`，保留原文件头并自动创建单次备份 `WPNAVRTE.txt.ifly-ndb.bak`；
  - 文本输出使用 CRLF 行尾、打包 BCD 频率与固定宽度字段校验，写入采用同目录原子交换与失败回滚；
  - 拒绝在无增量数据时安装空的 `AIRPORTS.dat` / `WPNAV*.txt` 覆盖文件，同时保留既有的非空手工增量文件。
- **TFDi MD-11**：
  - 保留 JSON 字段顺序（`serde_json` `preserve_order`），增量复用基准目录既有 ID 并重映射外键；
  - 根据 `RTE_SEG.csv` 的 `CODE_DIR` 与目标目录现有 `Airways.json` / `AirwayLegs.json` 的双向镜像模式生成航路与反向航段；
  - 自动过滤 ZULS 特定非标准终端程序，并清理多余的 `ProcedureLegs/TermID_*.json` 文件。

## 开发与目录结构

```text
src/
  lib.rs              # 统一库入口（导出 shared / ifly / tfdi）
  main.rs             # 统一 CLI（clap）与交互式分发入口
  shared/             # 共享 SQLite 只读连接、27 表校验与 DFDv2 适配器、MSFS 路径探测、CRLF/GBK IO
  ifly/               # iFly 737 MAX 航路/终端程序/地磁模型/layout.json/校验模块
  tfdi/               # TFDi MD-11 内存 DfdCatalog 加载、JSON 表导出、航路镜像合并、TerminalLegs 导出模块
tests/
  unified_conversion.rs  # 使用同一份 2612 DFDv2 db.s3db 与 RTE_SEG.csv 的端到端集成测试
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

## 许可证

本项目采用 **GPL-3.0-only** 许可证，详见 [LICENSE](LICENSE)。第三方组件声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
