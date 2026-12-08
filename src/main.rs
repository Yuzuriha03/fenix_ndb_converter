use std::path::PathBuf;
use std::thread;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, ValueEnum};

use fenix_ndb_converter::ifly::{self, IflyOptions, NavdataTarget};
use fenix_ndb_converter::shared::{db, prompt};
use fenix_ndb_converter::tfdi::{self, TfdiOptions, config::OutputLocation};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum ConvertTarget {
    /// Automatically detect installed simulators / infer from flags.
    Auto,
    /// Convert both iFly 737 MAX and TFDi MD-11.
    All,
    /// Convert only iFly 737 MAX supplemental navdata.
    Ifly,
    /// Convert only TFDi MD-11 Nav-Primary JSON navdata.
    Tfdi,
}

#[derive(Debug, Parser)]
#[command(
    author,
    version,
    about = "Convert Fenix db.s3db and NAIP RTE_SEG.csv for iFly 737 MAX and TFDi MD-11"
)]
struct Cli {
    /// Conversion target selection.
    #[arg(short = 't', long, value_enum, default_value_t = ConvertTarget::Auto)]
    target: ConvertTarget,
    /// Fenix db.s3db source database.
    #[arg(long)]
    db_path: Option<PathBuf>,
    /// NAIP RTE_SEG.csv airway segment file.
    #[arg(long, alias = "rte-seg-path")]
    csv_path: Option<PathBuf>,
    /// Do not wait ten seconds before exiting (useful for automation).
    #[arg(long)]
    no_countdown: bool,

    /// [iFly] Explicit Permanent/WPNAVRTE.txt path.
    #[arg(long)]
    route_file: Option<PathBuf>,
    /// [iFly] navdata root or its Permanent child.
    #[arg(long, alias = "ifly-path")]
    navdata_path: Option<PathBuf>,
    /// [iFly] First Fenix Terminal ID to convert (inclusive).
    #[arg(long)]
    start_terminal_id: Option<i64>,
    /// [iFly] Last Fenix Terminal ID to convert (inclusive).
    #[arg(long)]
    end_terminal_id: Option<i64>,
    /// [iFly] UTF-8 altitude correction file: procedure_file|section|altitude.
    #[arg(long)]
    altitude_overrides: Option<PathBuf>,
    /// [iFly] Do not update MSFS 2020 layout.json and manifest.json.
    #[arg(long)]
    skip_layout_update: bool,
    /// [iFly] Validate the Fenix database and iFly Permanent dataset without converting.
    #[arg(long)]
    validate_only: bool,

    /// [TFDi] Explicit Nav-Primary output directory (repeatable).
    #[arg(long)]
    tfdi_path: Vec<PathBuf>,
    /// [TFDi] Optional baseline Nav-Primary reference directory for incremental IDs/airway mirroring.
    #[arg(long)]
    tfdi_reference_dir: Option<PathBuf>,
    /// [TFDi] Explicit starting TerminalID for ProcedureLegs/TermID_*.json cleanup/export.
    #[arg(long)]
    tfdi_start_terminal_id: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TargetDecision {
    Run { ifly: bool, tfdi: bool },
    PromptBothDetected,
    PromptNeitherDetected,
}

fn main() {
    let cli = Cli::parse();
    let no_countdown = cli.no_countdown;

    if let Err(error) = run(cli) {
        eprintln!("处理失败: {error:#}");
        if !no_countdown {
            prompt::countdown_timer(10);
        }
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    if cli.validate_only {
        return run_validate_only(&cli);
    }

    if cli.target != ConvertTarget::Tfdi
        || cli.start_terminal_id.is_some()
        || cli.end_terminal_id.is_some()
    {
        let _ = ifly::resolve_terminal_range(cli.start_terminal_id, cli.end_terminal_id)?;
    }

    let interactive = is_interactive_session(&cli);

    let ifly_detect_handle = (cli.target != ConvertTarget::Tfdi
        && cli.route_file.is_none()
        && cli.navdata_path.is_none())
    .then(|| thread::spawn(ifly::auto_detect_targets));
    let tfdi_detect_handle = (cli.target != ConvertTarget::Ifly && cli.tfdi_path.is_empty())
        .then(|| thread::spawn(tfdi::config::auto_detect_targets));

    let db_path = match &cli.db_path {
        Some(path) => {
            let conn = db::open_fenix_connection(path)?;
            drop(conn);
            path.clone()
        }
        None => prompt::prompt_fenix_db_path()?,
    };

    let csv_path = match &cli.csv_path {
        Some(path) => {
            if !path.is_file() {
                bail!("RTE_SEG.csv 文件不存在: {}", path.display());
            }
            path.clone()
        }
        None => prompt::prompt_rte_seg_path()?,
    };

    let detected_ifly = match ifly_detect_handle {
        Some(handle) => join_worker(handle, "iFly 目录自动探测")?,
        None => Vec::new(),
    };
    let detected_tfdi = match tfdi_detect_handle {
        Some(handle) => join_worker(handle, "TFDi 目录自动探测")?,
        None => Vec::new(),
    };

    let (run_ifly, run_tfdi) =
        resolve_execution_targets(&cli, &detected_ifly, &detected_tfdi, interactive)?;

    let ifly_targets = if run_ifly {
        Some(ifly::resolve_targets(
            cli.route_file.clone(),
            cli.navdata_path.clone(),
            (!detected_ifly.is_empty()).then_some(detected_ifly),
            interactive,
        )?)
    } else {
        None
    };

    let tfdi_targets = if run_tfdi {
        Some(tfdi::config::resolve_targets(
            &cli.tfdi_path,
            (!detected_tfdi.is_empty()).then_some(detected_tfdi),
            interactive,
        )?)
    } else {
        None
    };

    let mut failures: Vec<String> = Vec::new();

    if let Some(targets) = ifly_targets {
        println!("\n=== 开始转换 iFly 737 MAX 导航数据 ===");
        let options = IflyOptions {
            route_file: cli.route_file.clone(),
            navdata_path: cli.navdata_path.clone(),
            start_terminal_id: cli.start_terminal_id,
            end_terminal_id: cli.end_terminal_id,
            altitude_overrides: cli.altitude_overrides.clone(),
            skip_layout_update: cli.skip_layout_update,
        };
        if let Err(error) = ifly::run(&db_path, &csv_path, &targets, &options) {
            eprintln!("[iFly] 转换失败: {error:#}");
            failures.push(format!("[iFly] {error:#}"));
        }
    }

    if let Some(targets) = tfdi_targets {
        println!("\n=== 开始转换 TFDi MD-11 导航数据 ===");
        let options = TfdiOptions {
            reference_dir: cli.tfdi_reference_dir.clone(),
            start_terminal_id: cli.tfdi_start_terminal_id,
        };
        if let Err(error) = tfdi::run(&db_path, &csv_path, &targets, &options) {
            eprintln!("[TFDi] 转换失败: {error:#}");
            failures.push(format!("[TFDi] {error:#}"));
        }
    }

    if !failures.is_empty() {
        bail!("部分或全部目标转换失败:\n{}", failures.join("\n"));
    }

    if !cli.no_countdown {
        prompt::countdown_timer(10);
    }

    Ok(())
}

fn run_validate_only(cli: &Cli) -> Result<()> {
    if cli.target == ConvertTarget::Tfdi {
        bail!("--validate-only 仅支持 iFly 数据集校验");
    }

    let navdata_path = if let Some(path) = &cli.navdata_path {
        ifly::normalize_navdata_root(path)
    } else if let Some(route_file) = &cli.route_file {
        ifly::derive_navdata_path(route_file)
    } else {
        bail!("--validate-only 需要同时提供 --navdata-path 或 --route-file");
    };

    let db_path = match &cli.db_path {
        Some(path) => path.clone(),
        None => prompt::prompt_fenix_db_path()?,
    };

    let report = ifly::validation::validate_reference_dataset(&db_path, &navdata_path)?;
    println!("{report}");
    Ok(())
}

fn is_interactive_session(cli: &Cli) -> bool {
    !(cli.db_path.is_some() && cli.csv_path.is_some() && cli.no_countdown)
}

fn infer_effective_targets(cli: &Cli, detected_ifly: bool, detected_tfdi: bool) -> TargetDecision {
    match cli.target {
        ConvertTarget::Ifly => TargetDecision::Run {
            ifly: true,
            tfdi: false,
        },
        ConvertTarget::Tfdi => TargetDecision::Run {
            ifly: false,
            tfdi: true,
        },
        ConvertTarget::All => TargetDecision::Run {
            ifly: true,
            tfdi: true,
        },
        ConvertTarget::Auto => {
            let has_ifly_flags = cli.route_file.is_some()
                || cli.navdata_path.is_some()
                || cli.start_terminal_id.is_some()
                || cli.end_terminal_id.is_some()
                || cli.altitude_overrides.is_some()
                || cli.skip_layout_update;
            let has_tfdi_flags = !cli.tfdi_path.is_empty()
                || cli.tfdi_reference_dir.is_some()
                || cli.tfdi_start_terminal_id.is_some();

            match (has_ifly_flags, has_tfdi_flags) {
                (true, false) => TargetDecision::Run {
                    ifly: true,
                    tfdi: false,
                },
                (false, true) => TargetDecision::Run {
                    ifly: false,
                    tfdi: true,
                },
                (true, true) => TargetDecision::Run {
                    ifly: true,
                    tfdi: true,
                },
                (false, false) => match (detected_ifly, detected_tfdi) {
                    (true, false) => TargetDecision::Run {
                        ifly: true,
                        tfdi: false,
                    },
                    (false, true) => TargetDecision::Run {
                        ifly: false,
                        tfdi: true,
                    },
                    (true, true) => TargetDecision::PromptBothDetected,
                    (false, false) => TargetDecision::PromptNeitherDetected,
                },
            }
        }
    }
}

fn resolve_execution_targets(
    cli: &Cli,
    detected_ifly: &[NavdataTarget],
    detected_tfdi: &[OutputLocation],
    interactive: bool,
) -> Result<(bool, bool)> {
    match infer_effective_targets(cli, !detected_ifly.is_empty(), !detected_tfdi.is_empty()) {
        TargetDecision::Run { ifly, tfdi } => Ok((ifly, tfdi)),
        TargetDecision::PromptBothDetected => {
            if !interactive {
                return Ok((true, true));
            }
            println!(
                "\n同时检测到 iFly 737 MAX ({} 个目录) 与 TFDi MD-11 ({} 个目录):",
                detected_ifly.len(),
                detected_tfdi.len()
            );
            for target in detected_ifly {
                println!(
                    "  [iFly] {} - {}",
                    target.source_label,
                    target.navdata_path.display()
                );
            }
            for target in detected_tfdi {
                println!("  [TFDi] {} - {}", target.label, target.path.display());
            }
            println!("请选择要转换的目标 [1=全部(默认) / 2=仅 iFly / 3=仅 TFDi]:");
            loop {
                let choice = match prompt::prompt_line("> ") {
                    Ok(line) => line,
                    Err(_) => return Ok((true, true)),
                };
                match choice.trim() {
                    "" | "1" => return Ok((true, true)),
                    "2" => return Ok((true, false)),
                    "3" => return Ok((false, true)),
                    _ => println!("无效选择，请输入 1、2 或 3（直接回车默认为 1）："),
                }
            }
        }
        TargetDecision::PromptNeitherDetected => {
            if !interactive {
                bail!(
                    "未检测到已安装的 iFly 或 TFDi 目录，请使用 --target 配合 --navdata-path / --route-file 或 --tfdi-path 手动指定"
                );
            }
            println!("\n未自动检测到已安装的 iFly 或 TFDi 导航数据目录，请选择需要手动指定的目标:");
            println!("  1) iFly 737 MAX");
            println!("  2) TFDi MD-11");
            println!("  3) 全部 (iFly 737 MAX + TFDi MD-11)");
            loop {
                let choice = prompt::prompt_line("请选择 [1/2/3]: ")
                    .context("未检测到已安装目录且无法交互读取目标选择，请通过 --navdata-path 或 --tfdi-path 手动指定")?;
                match choice.trim() {
                    "1" => return Ok((true, false)),
                    "2" => return Ok((false, true)),
                    "3" => return Ok((true, true)),
                    _ => println!("无效选择，请输入 1、2 或 3："),
                }
            }
        }
    }
}

fn join_worker<T>(handle: thread::JoinHandle<T>, task_name: &str) -> Result<T> {
    handle.join().map_err(|payload| {
        anyhow!(
            "{task_name}发生线程 panic: {}",
            panic_payload_to_string(payload)
        )
    })
}

fn panic_payload_to_string(payload: Box<dyn std::any::Any + Send + 'static>) -> String {
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => payload.downcast::<&'static str>().map_or_else(
            |_| "unknown panic payload".to_string(),
            |message| (*message).to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Cli, ConvertTarget, TargetDecision, infer_effective_targets, run_validate_only};

    #[test]
    fn parses_legacy_ifly_flags() {
        let cli = Cli::try_parse_from([
            "fenix_ndb_converter",
            "--db-path",
            "/tmp/db.s3db",
            "--csv-path",
            "/tmp/RTE_SEG.csv",
            "--navdata-path",
            "/tmp/navdata",
            "--start-terminal-id",
            "10",
            "--end-terminal-id",
            "20",
            "--skip-layout-update",
            "--no-countdown",
        ])
        .expect("parse legacy iFly flags");

        assert_eq!(cli.target, ConvertTarget::Auto);
        assert_eq!(
            infer_effective_targets(&cli, false, true),
            TargetDecision::Run {
                ifly: true,
                tfdi: false
            }
        );
    }

    #[test]
    fn parses_tfdi_flags_and_aliases() {
        let cli = Cli::try_parse_from([
            "fenix_ndb_converter",
            "--db-path",
            "/tmp/db.s3db",
            "--rte-seg-path",
            "/tmp/RTE_SEG.csv",
            "--tfdi-path",
            "/tmp/Nav-Primary-1",
            "--tfdi-path",
            "/tmp/Nav-Primary-2",
            "--tfdi-reference-dir",
            "/tmp/ref",
            "--tfdi-start-terminal-id",
            "100",
        ])
        .expect("parse TFDi flags");

        assert_eq!(cli.tfdi_path.len(), 2);
        assert_eq!(cli.tfdi_start_terminal_id, Some(100));
        assert_eq!(
            infer_effective_targets(&cli, true, false),
            TargetDecision::Run {
                ifly: false,
                tfdi: true
            }
        );
    }

    #[test]
    fn infers_both_when_both_flag_families_present_or_target_all() {
        let both_flags = Cli::try_parse_from([
            "fenix_ndb_converter",
            "--ifly-path",
            "/tmp/navdata",
            "--tfdi-path",
            "/tmp/Nav-Primary",
        ])
        .expect("parse combined flags");
        assert_eq!(
            infer_effective_targets(&both_flags, false, false),
            TargetDecision::Run {
                ifly: true,
                tfdi: true
            }
        );

        let target_all = Cli::try_parse_from(["fenix_ndb_converter", "--target", "all"])
            .expect("parse --target all");
        assert_eq!(
            infer_effective_targets(&target_all, false, false),
            TargetDecision::Run {
                ifly: true,
                tfdi: true
            }
        );
    }

    #[test]
    fn infers_auto_detection_branches_without_flags() {
        let bare = Cli::try_parse_from(["fenix_ndb_converter"]).expect("parse empty args");
        assert_eq!(
            infer_effective_targets(&bare, true, false),
            TargetDecision::Run {
                ifly: true,
                tfdi: false
            }
        );
        assert_eq!(
            infer_effective_targets(&bare, false, true),
            TargetDecision::Run {
                ifly: false,
                tfdi: true
            }
        );
        assert_eq!(
            infer_effective_targets(&bare, true, true),
            TargetDecision::PromptBothDetected
        );
        assert_eq!(
            infer_effective_targets(&bare, false, false),
            TargetDecision::PromptNeitherDetected
        );
    }

    #[test]
    fn validate_only_rejects_tfdi_target() {
        let cli = Cli::try_parse_from([
            "fenix_ndb_converter",
            "--target",
            "tfdi",
            "--validate-only",
            "--db-path",
            "/tmp/db.s3db",
            "--navdata-path",
            "/tmp/navdata",
        ])
        .expect("parse validate-only with tfdi target");

        let err = run_validate_only(&cli).expect_err("must reject tfdi target for validate-only");
        assert!(err.to_string().contains("仅支持 iFly"));
    }

    #[test]
    fn altitude_overrides_flag_infers_ifly_target() {
        let cli = Cli::try_parse_from([
            "fenix_ndb_converter",
            "--altitude-overrides",
            "/tmp/overrides.txt",
        ])
        .expect("parse --altitude-overrides");

        assert_eq!(
            cli.altitude_overrides.as_deref(),
            Some(std::path::Path::new("/tmp/overrides.txt"))
        );
        assert_eq!(
            infer_effective_targets(&cli, false, true),
            TargetDecision::Run {
                ifly: true,
                tfdi: false
            }
        );
    }
}
