# Changelog

## Unreleased

### Added
- 新增 GitHub Actions 完整 CI 与自动化发布工作流：
  - [`.github/workflows/ci.yml`](.github/workflows/ci.yml)：在全部分支推送（`branches: ["**"]`）、Pull Request 与手动触发时运行 `cargo fmt`、`cargo check`、`cargo clippy -D warnings`、`cargo test --all-targets`、`cargo test --doc`、`cargo doc`（`ubuntu-latest` 与 `windows-latest` 双平台矩阵）以及跨平台 release 二进制构建。
  - [`.github/workflows/release.yml`](.github/workflows/release.yml)：在推送 `v*` 标签或手动触发时复用校验门槛，打包 Linux / Windows 发布归档与 `SHA256SUMS.txt` 并自动发布 GitHub Release。
- 新增并完善项目文档体系：新增架构与 DFDv2 规格文档 [`docs/architecture.md`](docs/architecture.md) 与贡献及发布指南 [`CONTRIBUTING.md`](CONTRIBUTING.md)，并全面修订 [`README.md`](README.md) 与 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。

### Changed
- **输入端全面迁移至 Fenix 2612 DFDv2 格式（`db.s3db`）**：
  - 共享数据库校验层升级为校验 27 张 `tbl_*` 必需表与 `.s3db` 扩展名，改为从 `tbl_hdr_header.cycle` 解析 AIRAC 周期（兼容修订后缀），并新增 [`src/shared/dfd.rs`](src/shared/dfd.rs) 负责频率打包 BCD 编码、导航台/跑道/ILS 属性映射、机场/程序高度速度转换、并行跑道过渡展开与 `area_code = 'USA'` 增量尾段边界定位。
  - iFly 与 TFDi 输入适配层改为针对无索引的 `db.s3db` 进行单次顺序全表扫描并在内存中构建索引（TFDi 新增 [`src/tfdi/dfd_source.rs`](src/tfdi/dfd_source.rs) 统一构建 `DfdCatalog` 并解析程序外键与过渡顺序），不再执行高开销的全库无索引条件连接或分批查询。
  - **严格保持输出端零改动**：iFly 737 MAX 文本固定宽度/CRLF 格式及 TFDi MD-11 JSON 字段语义、序列化格式、增量 ID 映射、双向航路镜像与 `ZULS` 过滤行为均保持不变。
- 重写 [`tests/unified_conversion.rs`](tests/unified_conversion.rs) 集成测试以构造完整的 27 表 DFDv2 合成数据库，并补齐跑道扩展顺序、`PI` 推荐台过滤、`GY M` 复飞点、负下滑角、DME 坐标回退、外键闭合性与双机型重复运行幂等性断言。

### Fixed
- 修复 TFDi 并行导出 `export_ilses_table` 与 `Runways.json` 写入阶段之间的读写竞态条件：改为在并发启动前通过 `IlsesExportParams` 预采样所需的基准跑道与基准台快照，消除并发读到半写入文件的风险。
- 修复 TFDi `execute_multi_output_run` 与 `execute_shared_reference_run` 在共享/多输出并发执行时因嵌套 Rayon 线程池工作窃取导致的 ABBA 死锁：外层多目标并行改为使用 `std::thread::scope`。

## v3.0.0 - 2026-12-08

### Added
- 合并 `iFly-NDB` 与 `Fenix2TFDINavDataConverter` 为统一工具 `fenix_ndb_converter`（Rust edition `2024`），支持单次输入 Fenix `nd.db3` 与 NAIP `RTE_SEG.csv` 同时或按需转换 iFly 737 MAX 与 TFDi MD-11 导航数据。
- 新增统一 CLI 参数 `--target auto|all|ifly|tfdi` 及 TFDi 参数 `--tfdi-path`、`--tfdi-reference-dir`、`--tfdi-start-terminal-id`（同时完全兼容原 iFly 参数及 `--ifly-path`、`--rte-seg-path` 别名）。
- 新增 iFly 高度修正模块 `src/ifly/altitude.rs` 与 `--altitude-overrides` 参数，支持按 `相对程序文件|段名|高度` 规则在转换后插入或替换 `Altitude=`，并兼容跨平台 `SID`/`Sid` 子目录大小写。
- 抽离共享核心模块 `src/shared`（只读不可变 SQLite 连接与 23 表校验、AIRAC 周期解析、MSFS 2020/2024 路径探测、GBK 读取、CRLF 原子写入与交互式路径清理）。
- 引入 `icon.ico` Windows 应用图标资源与统一端到端集成测试 `tests/unified_conversion.rs`。

### Fixed
- 兼容带修订后缀的 Fenix `config.CycleName`（如 `2608n1` → `2608`），避免新版 Fenix 数据库触发周期解析失败。
- 放宽 `src/ifly/validation.rs` 中跨厂商记录数严格相等校验，避免不同厂商同 AIRAC 周期的合法基线误报失败。
- 修复 TFDi 显式指定 `--tfdi-reference-dir` 时预热阶段仍按输出目录读取表索引与航路基准的问题。
- 修复 `src/ifly/layout.rs` 在新版 Rust Clippy 下的 `clippy::map_or_identity` 告警。

## v2.1.0 - 2026-08-12

### Added
- 新增 Fenix 数据库与 iFly Permanent 数据集的结构与周期校验，支持在转换前执行只读预检，避免混用不同 AIRAC 周期。

### Fixed
- 修复 iFly 航路/程序映射与固定宽度输出，提升程序文件写入的一致性。
- 修复离场 SID 映射保留问题，避免生成结果丢失原有 iFly SID 关联。
- 规范化跑道记录输出，减少与 iFly 固定宽度格式不匹配的情况。

### Notes
- 本次 release 基于上一个 release `v2.0` 之后的 main 分支提交整理。