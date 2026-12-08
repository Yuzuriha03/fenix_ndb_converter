# 贡献与发布指南

感谢对 `fenix_ndb_converter` 的关注与贡献。本文档说明本项目的开发环境要求、代码与仓库规范、本地测试与 CI 对齐流程，以及版本发布步骤。

## 1. 开发环境要求

- **Rust 工具链**：需要 **Rust 1.88+（推荐使用最新 `stable`）**，并安装 `rustfmt` 与 `clippy` 组件。
  - GitHub Actions CI 在 `ubuntu-latest` 与 `windows-latest` 上均使用最新 `stable` 工具链。
  - [`Cargo.toml`](Cargo.toml) 中保留了 `edition = "2024"` 与 `rust-version = "1.85"` 元数据，但 [`src/tfdi/dfd_source.rs`](src/tfdi/dfd_source.rs)、[`src/tfdi/tables.rs`](src/tfdi/tables.rs) 与 [`src/tfdi/terminal_legs.rs`](src/tfdi/terminal_legs.rs) 已使用 Rust 1.88 稳定的 `if let ... && let ...`（let-chains）语法，因此本地编译请使用 Rust 1.88 或更高版本：

    ```bash
    rustup toolchain install stable --component rustfmt clippy
    rustup default stable
    ```

- **原生构建依赖**：`rusqlite` 开启了 `bundled` 特性并从源码静态编译 SQLite C 库，本地构建需要可用的 C 编译器（Linux 上为 `gcc` / `build-essential`，Windows 上为 Visual Studio C++ Build Tools）。

## 2. 代码与仓库规范

- **格式化规范**：遵循根目录 [`rustfmt.toml`](rustfmt.toml)：
  - `edition = "2024"`
  - `newline_style = "Unix"`
  - `use_field_init_shorthand = true`
- **行尾与编码规范**：遵循 [`.editorconfig`](.editorconfig) 与 [`.gitattributes`](.gitattributes)：
  - 默认采用 UTF-8 与 `LF` 行尾（`*.rs`、`*.toml`、`*.md`、`*.yml`、`*.yaml`、`*.json` 强制 `eol=lf`）。
  - 仅 `*.bat`、`*.cmd` 与 `LICENSE` 使用 `CRLF`；`*.md` 禁用自动裁剪行尾空白（保留 Markdown 双空格硬换行语义）。
  - `*.ico`、`*.exe`、`*.zip`、`*.dll`、`*.pdb`、`*.lib`、`*.obj` 按二进制处理。
- **输入 / 输出边界红线**：
  - 涉及 Fenix DFDv2（`db.s3db`）输入解析或性能重构时，**严禁破坏 iFly 737 MAX 与 TFDi MD-11 输出端语义、文本固定宽度 / `CRLF` 格式、TFDi JSON 序列化字段、增量 ID 映射、双向航路镜像及 `ZULS` 过滤逻辑**（详见 [`docs/architecture.md`](docs/architecture.md)）。
- **质量与依赖纪律**：
  - 禁止通过新增未批准的 `#[allow(clippy::...)]` 属性或删改测试断言来绕过 Clippy 或测试检查。
  - 所有构建、检查与测试命令必须附带 `--locked`，确保 [`Cargo.lock`](Cargo.lock) 与 [`Cargo.toml`](Cargo.toml) 保持同步。

## 3. 测试说明与本地 CI 对齐检查

当前测试套件共包含 **61 项测试**：

| 测试类别 | 数量 | 覆盖范围 | 位置 |
| :--- | :---: | :--- | :--- |
| 库单元测试 | 54 | DFDv2 属性编码、`tbl_hdr_header.cycle` 解析、地磁模型、高度规则、iFly/TFDi 核心映射逻辑等 | `src/` 各模块 `#[cfg(test)]` |
| CLI 二进制测试 | 6 | `--target` 解析、`--validate-only`、参数别名与互斥参数校验 | [`src/main.rs`](src/main.rs) |
| 端到端集成测试 | 1 | 完整构造 27 张 `tbl_*` 合成 DFDv2 库与 `RTE_SEG.csv`，验证双目标输出、增量重跑幂等性与外键闭合性 | [`tests/unified_conversion.rs`](tests/unified_conversion.rs) |

提交代码前，请在本地依次运行与 CI 完全一致的检查门禁，确保全部零警告通过：

```bash
cargo fmt --all -- --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo test --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked
```

若修改或新增了项目文档，还应检查所有 Markdown 相对路径链接均指向仓库内真实存在的文件。

## 4. CI/CD 与版本发布流程

- **持续集成**：[`.github/workflows/ci.yml`](.github/workflows/ci.yml)
  - 在全部分支推送（`push branches: ["**"]`）、Pull Request（`pull_request`）及手动触发（`workflow_dispatch`）时自动运行。
  - 包含三个作业：`fmt`（代码格式检查）、`check-and-test`（`ubuntu-latest` + `windows-latest` 矩阵，执行检查、Clippy、全目标测试、文档测试与文档构建）、`build-release`（跨平台 release 编译验证）。
- **自动化发布**：[`.github/workflows/release.yml`](.github/workflows/release.yml)
  - 在推送 `v*` 标签或手动触发（`workflow_dispatch`）时运行。
  - 依次执行 `verify`（全套 CI 校验复核）→ `package`（构建并打包 Linux / Windows 发布归档）→ `publish`（生成 `SHA256SUMS.txt` 并创建/更新 GitHub Release）。

### 标准发版步骤

1. 在 [`Cargo.toml`](Cargo.toml) 中更新版本号（`version`），并执行 `cargo check --all-targets` 更新 [`Cargo.lock`](Cargo.lock) 中的对应包版本记录。
2. 在 [`CHANGELOG.md`](CHANGELOG.md) 中将 `## Unreleased` 的条目整理归档为 `## vX.Y.Z - YYYY-MM-DD`。
3. 提交变更并合入 `main` 分支，确认 GitHub Actions `CI` 工作流全部通过。
4. 在最新的 `main` 提交上创建并推送版本标签，触发自动打包发布：

   ```bash
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

5. 在仓库 GitHub Releases 页面确认 Linux / Windows 归档产物与 `SHA256SUMS.txt` 均已上传且工作流成功完成。
