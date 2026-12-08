pub mod altitude;
pub mod enroute;
pub mod geomag;
pub mod layout;
pub mod terminal;
pub mod validation;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::{Context, Result, anyhow, bail};
use rayon::ThreadPoolBuilder;
use rayon::prelude::*;

use crate::shared::{db, env, io, prompt};

#[derive(Debug, Clone)]
pub struct NavdataTarget {
    pub source_label: String,
    pub route_file: PathBuf,
    pub navdata_path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct IflyOptions {
    pub route_file: Option<PathBuf>,
    pub navdata_path: Option<PathBuf>,
    pub start_terminal_id: Option<i64>,
    pub end_terminal_id: Option<i64>,
    pub altitude_overrides: Option<PathBuf>,
    pub skip_layout_update: bool,
}

pub fn run(
    db_path: &Path,
    csv_path: &Path,
    targets: &[NavdataTarget],
    options: &IflyOptions,
) -> Result<()> {
    if targets.is_empty() {
        bail!("未指定任何 iFly 目标目录");
    }

    let terminal_range =
        resolve_terminal_range(options.start_terminal_id, options.end_terminal_id)?;

    let (enroute_res, terminal_res) = rayon::join(
        || -> Result<Option<enroute::PreparedEnrouteData>> {
            let conn = db::open_fenix_connection_unchecked(db_path).with_context(|| {
                format!("Enroute 预加载时无法连接数据库: {}", db_path.display())
            })?;
            enroute::prepare(&conn, csv_path)
                .with_context(|| format!("Enroute 预加载失败: {}", csv_path.display()))
        },
        || -> Result<terminal::PreparedTerminalData> {
            let conn = db::open_fenix_connection_unchecked(db_path).with_context(|| {
                format!("Terminals 预加载时无法连接数据库: {}", db_path.display())
            })?;
            terminal::prepare(&conn, terminal_range)
                .with_context(|| format!("Terminals 预加载失败: terminal_range={terminal_range:?}"))
        },
    );

    let prepared_enroute = enroute_res?.map(Arc::new);
    let prepared_terminal = Arc::new(terminal_res?);

    announce_navdata_targets(targets);

    let thread_count = directory_worker_count(targets.len());
    if targets.len() > 1 {
        println!("检测到 {} 个 iFly navdata 目录", targets.len());
    }

    if thread_count <= 1 {
        for target in targets {
            process_navdata_target(
                target,
                prepared_enroute.as_deref(),
                prepared_terminal.as_ref(),
                options.skip_layout_update,
                options.altitude_overrides.as_deref(),
            )?;
        }
    } else {
        let pool = ThreadPoolBuilder::new()
            .num_threads(thread_count)
            .build()
            .context("无法创建 iFly 目录级线程池")?;

        let results = pool.install(|| {
            targets
                .par_iter()
                .map(|target| {
                    process_navdata_target(
                        target,
                        prepared_enroute.as_deref(),
                        prepared_terminal.as_ref(),
                        options.skip_layout_update,
                        options.altitude_overrides.as_deref(),
                    )
                })
                .collect::<Vec<_>>()
        });

        for result in results {
            result?;
        }
    }

    Ok(())
}

pub fn auto_detect_targets() -> Vec<NavdataTarget> {
    let cfg_candidates = [
        (
            "MSFS2020 (Microsoft Store)",
            env::msfs_2020_store_user_cfg(),
        ),
        (
            "MSFS2020 (Steam)",
            env::msfs_2020_steam_user_cfg(&env::expand_env(r"%AppData%")),
        ),
    ];

    let mut route_files = vec![
        (
            "MSFS2024 (Microsoft Store)".to_string(),
            env::msfs_2024_store_wasm_root()
                .join("MSFS2020")
                .join("ifly-aircraft-737max8")
                .join("work")
                .join("navdata")
                .join("Permanent")
                .join("WPNAVRTE.txt"),
        ),
        (
            "MSFS2024 (Steam)".to_string(),
            env::msfs_2024_steam_wasm_root()
                .join("MSFS2020")
                .join("ifly-aircraft-737max8")
                .join("work")
                .join("navdata")
                .join("Permanent")
                .join("WPNAVRTE.txt"),
        ),
    ];

    for (name, cfg_path) in cfg_candidates {
        match env::read_msfs_installed_packages_path(&cfg_path) {
            Ok(Some(installed_packages_path)) => {
                let route_file = installed_packages_path
                    .join("Community")
                    .join("ifly-aircraft-737max8")
                    .join("Data")
                    .join("navdata")
                    .join("Permanent")
                    .join("WPNAVRTE.txt");
                route_files.push((name.to_string(), route_file));
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("读取 {} 失败: {error:#}", cfg_path.display());
            }
        }
    }

    route_files
        .into_iter()
        .filter(|(_, route_file)| route_file.exists())
        .map(|(source_label, route_file)| NavdataTarget {
            source_label,
            navdata_path: derive_navdata_path(&route_file),
            route_file,
        })
        .collect()
}

pub fn resolve_targets(
    route_file: Option<PathBuf>,
    navdata_path: Option<PathBuf>,
    predetected: Option<Vec<NavdataTarget>>,
    interactive: bool,
) -> Result<Vec<NavdataTarget>> {
    if let Some(route_file) = route_file {
        let navdata = navdata_path
            .map(|path| normalize_navdata_root(&path))
            .unwrap_or_else(|| derive_navdata_path(&route_file));
        return Ok(vec![NavdataTarget {
            source_label: "手动指定".to_string(),
            route_file,
            navdata_path: navdata,
        }]);
    }

    if let Some(navdata) = navdata_path {
        let navdata = normalize_navdata_root(&navdata);
        let route = navdata.join("Permanent").join("WPNAVRTE.txt");
        return Ok(vec![NavdataTarget {
            source_label: "手动指定".to_string(),
            route_file: route,
            navdata_path: navdata,
        }]);
    }

    let detected = predetected.unwrap_or_else(auto_detect_targets);
    if !detected.is_empty() {
        return Ok(detected);
    }

    if !interactive {
        bail!("未检测到 iFly 航路文件目录，请通过 --navdata-path 或 --route-file 手动指定");
    }

    eprintln!("无法找到 iFly 航路文件目录，请手动指定路径：");
    let route_file = prompt::prompt_path(
        "请输入 iFly 航路文件路径(位于 Community\\ifly-aircraft-737max8\\Data\\navdata\\Permanent\\WPNAVRTE.txt)：",
        "WPNAVRTE.txt",
    )?;
    let navdata = derive_navdata_path(&route_file);
    Ok(vec![NavdataTarget {
        source_label: "手动指定".to_string(),
        route_file,
        navdata_path: navdata,
    }])
}

/// Accept either the `navdata` root or its `Permanent` child.
pub fn normalize_navdata_root(path: &Path) -> PathBuf {
    if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("Permanent"))
    {
        return path
            .parent()
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf);
    }
    path.to_path_buf()
}

pub fn derive_navdata_path(route_file: &Path) -> PathBuf {
    route_file
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| route_file.to_path_buf(), Path::to_path_buf)
}

pub fn resolve_terminal_range(
    start_terminal_id: Option<i64>,
    end_terminal_id: Option<i64>,
) -> Result<Option<(i64, Option<i64>)>> {
    match (start_terminal_id, end_terminal_id) {
        (Some(start), Some(end)) if end < start => {
            bail!("结束 TerminalID 不能小于起始 TerminalID")
        }
        (Some(start), Some(end)) => Ok(Some((start, Some(end)))),
        (Some(start), None) => Ok(Some((start, None))),
        (None, Some(_)) => bail!("提供结束 TerminalID 时也需要提供起始 TerminalID"),
        (None, None) => Ok(None),
    }
}

pub fn announce_navdata_targets(targets: &[NavdataTarget]) {
    if targets.is_empty() {
        return;
    }

    if targets.len() == 1 {
        let target = &targets[0];
        println!(
            "检测到 iFly 航路文件目录: {} 目录 - {}",
            target.source_label,
            target.route_file.display()
        );
        return;
    }

    println!("找到多个 iFly 航路文件目录，将自动处理所有目录:");
    for (index, target) in targets.iter().enumerate() {
        println!(
            "{}: {} 目录 - {}",
            index + 1,
            target.source_label,
            target.route_file.display()
        );
    }
}

pub fn sync_supplemental_ident(navdata_path: &Path, revision: &str) -> Result<()> {
    let supplemental_path = navdata_path.join("Supplemental");
    if !supplemental_path.exists() {
        return Ok(());
    }

    let ident_path = supplemental_path.join("FMC_Ident.txt");
    let has_payload = walkdir::WalkDir::new(&supplemental_path)
        .min_depth(1)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .any(|entry| {
            entry.file_type().is_file()
                && entry.path() != ident_path
                && entry.metadata().is_ok_and(|metadata| metadata.len() > 0)
        });

    if has_payload {
        let cycle = db::fenix_airac_cycle(revision).with_context(|| {
            format!("Fenix tbl_hdr_header.cycle 无效，拒绝写入 Supplemental: {revision:?}")
        })?;
        io::write_text_file(&ident_path, &format!("[Ident]\nSuppData=NAIP-{cycle}\n"))?;
    } else if ident_path.exists() {
        fs::remove_file(&ident_path)
            .with_context(|| format!("无法删除无数据的 {}", ident_path.display()))?;
    }
    Ok(())
}

pub fn update_layout_json(navdata_path: &Path) -> Result<()> {
    let package_root = navdata_path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| anyhow!("无法推导 layout.json 所在目录"))?;
    let layout_json_path = package_root.join("layout.json");
    if !layout_json_path.exists() {
        eprintln!("未找到 layout.json 文件: {}", layout_json_path.display());
        return Ok(());
    }

    layout::update_layout_json(&layout_json_path)?;
    Ok(())
}

fn process_navdata_target(
    target: &NavdataTarget,
    prepared_enroute: Option<&enroute::PreparedEnrouteData>,
    prepared_terminals: &terminal::PreparedTerminalData,
    skip_layout_update: bool,
    altitude_overrides: Option<&Path>,
) -> Result<()> {
    let target_label = target.source_label.as_str();

    validation::validate_navdata_cycle(&target.navdata_path, prepared_terminals.revision())
        .with_context(|| format!("iFly 数据预检失败: {}", target.navdata_path.display()))?;

    if let Some(prepared_enroute) = prepared_enroute {
        enroute::write_prepared(prepared_enroute, &target.route_file, &target.navdata_path)
            .with_context(|| format!("处理 Enroute 失败: {}", target.navdata_path.display()))?;
        println!("[{target_label}] Enroute 数据转换完毕");
    }

    terminal::write_prepared(prepared_terminals, &target.navdata_path)
        .with_context(|| format!("处理 Terminal 失败: {}", target.navdata_path.display()))?;
    if let Some(override_path) = altitude_overrides {
        let count = altitude::apply_file(&target.navdata_path, override_path)
            .with_context(|| format!("应用高度修正失败: {}", override_path.display()))?;
        println!("[{target_label}] 已应用 {count} 条高度修正");
    }
    println!("[{target_label}] Terminal 数据转换完毕");

    sync_supplemental_ident(&target.navdata_path, prepared_terminals.revision())?;

    if !skip_layout_update && !target_label.starts_with("MSFS2024") {
        update_layout_json(&target.navdata_path)?;
    }
    Ok(())
}

fn directory_worker_count(target_count: usize) -> usize {
    if target_count <= 1 {
        return 1;
    }

    let available = thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(1);
    available.min(target_count).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{normalize_navdata_root, resolve_terminal_range};

    #[test]
    fn accepts_navdata_root_or_permanent_child() {
        assert_eq!(
            normalize_navdata_root(Path::new("/aircraft/navdata")),
            Path::new("/aircraft/navdata")
        );
        assert_eq!(
            normalize_navdata_root(Path::new("/aircraft/navdata/Permanent")),
            Path::new("/aircraft/navdata")
        );
    }

    #[test]
    fn preserves_explicit_terminal_end() {
        assert_eq!(
            resolve_terminal_range(Some(10), Some(20)).unwrap(),
            Some((10, Some(20)))
        );
        assert!(resolve_terminal_range(Some(20), Some(10)).is_err());
    }
}
