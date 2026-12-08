# 系统架构与 Fenix 2612 DFDv2 输入规范

本文档说明 `fenix_ndb_converter` v3.0.0 的模块化架构、Fenix 2612 DFDv2（`db.s3db`）纯输入端适配规范、双机型输出端不变性约束以及多线程并发模型。

## 1. 总体架构与数据流

本项目严格遵循**纯输入适配、输出零改动**原则：共享数据库与文本基础层读取 Fenix DFDv2 `db.s3db` 与 NAIP `RTE_SEG.csv`，随后分别驱动 iFly 737 MAX 与 TFDi MD-11 两条转换管道。

```mermaid
flowchart LR
    DB["Fenix db.s3db (DFDv2 27 表 / 无索引)"] --> SHARED["src/shared (只读校验 + DFDv2 适配器)"]
    CSV["NAIP RTE_SEG.csv (GBK / UTF-8)"] --> IFLY["src/ifly (Enroute / Terminal / Geomag / Altitude)"]
    CSV --> TFDI["src/tfdi (DfdCatalog 内存目录 + 双向镜像 + JSON)"]
    SHARED --> IFLY
    SHARED --> TFDI
    IFLY --> IFLY_OUT["iFly Supplemental + Permanent/WPNAVRTE.txt (CRLF 定宽)"]
    TFDI --> TFDI_OUT["TFDi Nav-Primary (11 张 JSON + ProcedureLegs)"]
```

## 2. 模块职责一览

| 模块 / 文件 | 职责说明 |
| :--- | :--- |
| [src/main.rs](../src/main.rs) | 统一 CLI（`clap`）解析、目标自动推断（`auto`/`all`/`ifly`/`tfdi`）、交互式提示与退出倒计时控制 |
| [src/lib.rs](../src/lib.rs) | 对外统一导出 `shared`、`ifly` 与 `tfdi` 库模块 |
| [src/shared/db.rs](../src/shared/db.rs) | 校验 `.s3db` 扩展名与 27 张 `tbl_*` 必需表、`immutable=1` 只读连接、读优化 PRAGMA 及 `tbl_hdr_header.cycle` 解析 |
| [src/shared/dfd.rs](../src/shared/dfd.rs) | DFDv2 核心无状态适配器（`area_code='USA'` 边界定位、BCD 频率、分类/表面/ILS/高度/速度转换、`RWxxB` 展开等） |
| [src/shared/env.rs](../src/shared/env.rs) | Windows 环境变量展开、MSFS 2020 `UserCfg.opt` 读取与模拟器安装路径拼接 |
| [src/shared/io.rs](../src/shared/io.rs) | GBK/UTF-8 读取、CRLF 行尾规范化与同目录临时文件原子写入 |
| [src/shared/prompt.rs](../src/shared/prompt.rs) | 交互式终端读取、PowerShell `& '...'` 与引号路径清洗 |
| [src/ifly/validation.rs](../src/ifly/validation.rs) | 只读校验 Fenix 27 表与 iFly `Permanent` 基线目录（拒绝不同 AIRAC 周期混用） |
| [src/ifly/enroute/mod.rs](../src/ifly/enroute/mod.rs) | 单次扫描 `db.s3db` 生成 iFly `AIRPORTS.dat`、`WPNAVAPT.txt`、`WPNAVAID.txt`、`WPNAVFIX.txt` 与 `Supp/*.supp` |
| [src/ifly/enroute/route.rs](../src/ifly/enroute/route.rs) | 解析 `RTE_SEG.csv`、匹配终端/航路/导航台坐标并生成/合并 `Permanent/WPNAVRTE.txt`（含单次 `.bak` 备份） |
| [src/ifly/terminal.rs](../src/ifly/terminal.rs) | 解析 `tbl_pd_sids` / `tbl_pe_stars` / `tbl_pf_iaps`，非交错展开 `RWxxB`，应用 MAP/坐标消歧并增量写入 `.sid`/`.star`/`.app` |
| [src/ifly/altitude.rs](../src/ifly/altitude.rs) | 按 `--altitude-overrides` 规则替换或插入终端程序特定段的 `Altitude=`（支持 `SID`/`Sid` 大小写兼容与路径逃逸校验） |
| [src/ifly/geomag/](../src/ifly/geomag/magnetic.rs) | 内嵌 `WMMHR-2025` 高分辨率地磁模型，批量计算跑道真/磁航向所需磁偏角 |
| [src/ifly/layout.rs](../src/ifly/layout.rs) | 原生 Rust 实现 MSFS 2020 `layout.json` / `manifest.json` 内容与总大小更新 |
| [src/tfdi/dfd_source.rs](../src/tfdi/dfd_source.rs) | 单次全表顺序扫描构筑内存目录 `DfdCatalog`，执行 `Waypoints`/`Navaids`/`Center` 多候选消歧与 `Terminals` 解析 |
| [src/tfdi/mod.rs](../src/tfdi/mod.rs) | TFDi 预热线程池管理、基准目录自动/显式选择及并行 JSON 表/程序段协调 |
| [src/tfdi/waypoints.rs](../src/tfdi/waypoints.rs) | 8 张基础参考表与 `Terminals.json` 的增量 ID 对齐、外键重映射及导出 |
| [src/tfdi/tables.rs](../src/tfdi/tables.rs) | JSON 既有 ID 扫描与增量数组尾部零重序列化追加写入 |
| [src/tfdi/db_json.rs](../src/tfdi/db_json.rs) | JSON 字段顺序保留、`Longtitude` → `Longitude` 规范化、数字格式化与 CSV 快速切片 |
| [src/tfdi/airways.rs](../src/tfdi/airways.rs) | 协同 `rte_seg` 与 `merge` 模块构建 `Airways.json` 与 `AirwayLegs.json` |
| [src/tfdi/terminal_legs.rs](../src/tfdi/terminal_legs.rs) | 坐标回填、FAF/MAP 标志判定、`ProcedureLegs/TermID_*.json` 并发序列化与过期清理 |
| [src/tfdi/terminal_filters.rs](../src/tfdi/terminal_filters.rs) | `ZULS` 非标准终端程序过滤逻辑 |
| [src/tfdi/stats.rs](../src/tfdi/stats.rs) & [config.rs](../src/tfdi/config.rs) | TFDi 导出耗时统计、目录准备与起始 `TerminalID` 探测 |
| [tests/unified_conversion.rs](../tests/unified_conversion.rs) | 27 表 DFDv2 合成数据库端到端集成测试（覆盖双机型输出、外键闭合与重复运行幂等性） |

## 3. Fenix 2612 DFDv2 (`db.s3db`) 输入适配规范

### 3.1 27 张必需数据表清单

[`validate_required_tables`](../src/shared/db.rs) 强制要求 SQLite 数据库包含以下 27 张 `tbl_*` 表（大小写不敏感匹配）：

- **头部元数据**：`tbl_hdr_header`
- **机场、跑道与进近辅助**：`tbl_pa_airports`、`tbl_pb_gates`、`tbl_pg_runways`、`tbl_pi_localizers_glideslopes`、`tbl_pm_localizer_marker`、`tbl_pp_pathpoint`、`tbl_ps_airport_msa`、`tbl_pt_gls`、`tbl_pv_airport_communication`
- **导航台与航路点**：`tbl_d_vhfnavaids`、`tbl_db_enroute_ndbnavaids`、`tbl_pn_terminal_ndbnavaids`、`tbl_ea_enroute_waypoints`、`tbl_pc_terminal_waypoints`
- **终端程序**：`tbl_pd_sids`、`tbl_pe_stars`、`tbl_pf_iaps`
- **航路、等待与空域参考**：`tbl_as_grid_mora`、`tbl_ep_holdings`、`tbl_er_enroute_airways`、`tbl_eu_enroute_airway_restriction`、`tbl_ev_enroute_communication`、`tbl_tc_cruising_tables`、`tbl_uc_controlled_airspace`、`tbl_uf_fir_uir`、`tbl_ur_restrictive_airspace`

### 3.2 无索引全表扫描架构策略

Fenix 2612 DFDv2 的 `db.s3db` 文件**没有任何索引、整型主键或外键列**（全部以逻辑字符串键关联）。为此输入层强制采用以下读取策略：

1. 连接参数使用 `?immutable=1` 与 `SQLITE_OPEN_READ_ONLY`，并配置 `cache_size = -200000`、`temp_store = MEMORY`、`mmap_size = 256MB`。
2. 严禁 `WHERE ... IN (...)` 分批回表或跨表无索引 SQL `JOIN`；所有查询均为单次全表顺序扫描（或基于隐式 `rowid > anchor` 的顺序扫描），将机场、跑道、导航台与航路点一次性装入内存哈希索引。

### 3.3 AIRAC 周期与 `area_code = 'USA'` 尾段边界

- **AIRAC 周期解析**：从 `tbl_hdr_header.cycle` 读取周期字符串并由 `fenix_airac_cycle` 提取前 4 位数字（例如 `2612n1` → `2612`）。
- **增量尾段定位**：DFDv2 中全球基线在前、`area_code = 'EEU'` 的 NAIP 增量尾段在后。[`area_tail_start_rowid`](../src/shared/dfd.rs) 通过 `SELECT MAX(rowid) FROM <table> WHERE area_code = 'USA'` 确定基线终点，随后仅处理 `rowid > anchor` 的增量记录（覆盖 iFly 全部实体表以及双机型的 `tbl_pd_sids` / `tbl_pe_stars` / `tbl_pf_iaps` 终端程序表）。

### 3.4 核心字段与编码映射表

所有输入转换规则集中在 [src/shared/dfd.rs](../src/shared/dfd.rs)、[src/ifly/](../src/ifly/enroute/mod.rs) 与 [src/tfdi/dfd_source.rs](../src/tfdi/dfd_source.rs)：

| 维度 | 2612 DFDv2 输入列 / 值 | 适配规则与输出内部语义 |
| :--- | :--- | :--- |
| **频率 Packed BCD** | 浮点 `MHz` / `kHz`（如 `114.70` / `360.0`） | `(freq * 10_000.0).round() as u64` 逐位编码为十六进制 BCD（如 `111.50` → `0x1115000` / `17911808`，`360.0` → `0x3600000` / `56623104`） |
| **VHF 导航台类型** | `tbl_d_vhfnavaids.navaid_class` 前 2 字节 | `'V '`→`1`（VOR），`'VT'`→`2`，`' T'`/`' M'`→`3`，`'VD'`→`4`（VOR/DME），`' I'`→`8`（ILS/DME），`' D'`→`9`（DME）；其余→`1` |
| **VHF 用途映射** | `tbl_d_vhfnavaids.navaid_class[2]` | `'H'`→`"B"`，`'L'`→`"T"`，`'T'`/`'U'`/其余→`"H"` |
| **NDB 用途映射** | `tbl_db_*` / `tbl_pn_*` `navaid_class[2..4]` | `b2='H'`→`"B"`，`b2='L'`→`"T"`，`b2='M'`→`"L"`，`b2=' ' && b3=' '`→`"B"`，其余（含 `'H  W '`）→`"H"`；`type_code` 固定 `5` |
| **ILS/DME 与坐标回退** | `tbl_d_vhfnavaids` + `tbl_pi_*` | `COALESCE(navaid_latitude, dme_latitude)` 回退 DME 坐标；`navaid_class[1] == 'I'` 且非空 `airport_identifier` 标记 TFDi `Ilses.HasDme = 1` |
| **跑道表面与前缀** | `tbl_pg_runways.surface_code` / `runway_identifier` | `ASPH/BITU/BRCK/CONC/MACA/PAVD/SELD/TARM`→`"ASP"`，`WATE`→`"WAT"`，`UNKN`/`NULL`→`"U"`，其余→`"GRE"`；去除前导 `"RW"` |
| **ILS 类别** | `tbl_pi_*.ils_mls_gls_category` | `'1'`→`1`，`'2'`→`2`，`'3'`/`'I'`/`'L'`→`3`，其余→`0` |
| **并行跑道展开** | `transition_identifier = 'RWxxB'` | 按 `(route_type, effective_key)` 聚合全部航段后整段按顺序展开为该机场匹配 `RWxx*` 跑道列表（无匹配时回退 `RWxxL` + `RWxxR`），避免航段交错 |
| **默认过渡补全** | `transition_identifier IS NULL` | 非 IAP（`Proc != 3`）且 `route_type` 为 `'2'` 或 `'5'` 时映射为 `"ALL"` |
| **FlyOver / MAP** | `waypoint_description_code` | 第 2 字节（idx 1）为 `'Y'`/`'B'` 判定 `IsFlyOver`；第 4 字节（idx 3）为 `'M'` 判定 `Alt = "MAP"` 与 `IsMAP` |
| **高度约束格式** | `altitude_description` + `altitude1/2` | `'+'`/`'J'`→`<a1>A`，`'-'`→`<a1>B`，`'B'`→`<a1>B<a2>A`，其余→`<a1>`（非负右对齐补 0 至 5 位） |
| **速度限制描述** | `speed_limit_description` | `'+'`→`"A"`，`'-'`→`"B"`，其余→`None` |
| **下滑角** | `vertical_angle` | 取反（`-3.0` → `3.0`，保留 `0.0`），确保下游均使用正下滑角 |
| **等待时间转距离** | `route_distance_holding_distance_time` | 若为 `'T'` 且 `distance_time` 非空则固定映射为 `4.0`（分钟折算距离） |
| **外键表过滤与圆心** | `*_ref_table`、`path_termination` | `Wpt`/`Center` 接受 `"EA"\|"PC"\|"D "\|"DB"\|"PN"`；`Nav` 仅接受 `"D "\|"DB"\|"PN"`（显式排除 `"PI"` / `"PG"`）；`RF` 或 `center_ref_table == "PC"` 时解析圆心坐标/ID |
| **IAP 元数据** | `tbl_pf_iaps` | `extract_iap_runway` 从程序名或 `"PG"` 跑道航点提取跑道，`format_iap_full_name` 按 `route_type` 拼接标准程序标签（如 `I01L ILS 01L`） |

## 4. 输出端不变性约束与安全机制

- **iFly 737 MAX**：
  - `AIRPORTS.dat`（每条 25 字节）、`WPNAVAPT.txt`（74..=75 字节）、`WPNAVAID.txt`（61..=62 字节）、`WPNAVFIX.txt`（50 字节）保持严格定宽 ASCII 与 CRLF 行尾，写入前若无新增记录不覆盖既有非空文件；
  - `WPNAVRTE.txt` 保留文件头并在首次写入前创建单次备份 `WPNAVRTE.txt.ifly-ndb.bak`；
  - 所有文本写出均通过临时文件原子重命名替换。
- **TFDi MD-11**：
  - 保留 `serde_json` `preserve_order` 字段顺序，统一消除旧版 `"Longtitude"` 拼写；
  - 增量运行优先复用既有基准 JSON 中的 ID，并按新旧 ID 映射重映射全部下游外键；
  - 自动剔除 `ZULS` 历史非标准终端程序（`Name` 或 `FullName` 以 `DEP`、`EO`、`R` 开头，或匹配 `DUM08A`、`DUM09A`、`DUM10A`、`DUM28A`、`IGD10A`、`IGD28A`、`IKU10A`、`IKU28A` 前缀）及对应过期的 `ProcedureLegs/TermID_*.json`。

## 5. 并发模型与竞态/死锁防护

TFDi 转换阶段通过分层并发兼顾速度与确定性：

1. **避免 Rayon ABBA 窃取死锁（`std::thread::scope`）**：`start_rte_seg_prewarm` 与 `start_airway_reference_json_prewarm` 在后台线程中内部调用了全局 Rayon 池（`rayon::join` / `par_iter`）。[`execute_multi_output_run`](../src/tfdi/mod.rs) 与 [`execute_shared_reference_run`](../src/tfdi/mod.rs) 改用 `std::thread::scope` 在独立 OS 线程运行纯顺序的 `DfdCatalog::load`，而由调用方非 Rayon 线程负责 `JoinHandle::join()`，防止 Rayon 工作线程在窃取任务后阻塞等待自己所处任务的派生线程。
2. **消除并行写表竞态（写前预采样）**：在启动 `EXPORT_TABLES` 的 `into_par_iter` 之前，[`export_db3_to_json`](../src/tfdi/mod.rs) 先在单线程阶段完成 `Terminals.json` 全行读取与 `existing_runway_ids` 预采样（传入 [`IlsesExportParams`](../src/tfdi/waypoints.rs)），彻底消除并行写入 `Runways.json` 时 `Ilses` 读到本轮新写入跑道导致漏导出 ILS 的竞态，同时保障双轮重复运行 100% 幂等。
