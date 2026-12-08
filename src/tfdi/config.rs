use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::shared::{env, prompt};

#[derive(Clone, Debug)]
pub struct OutputLocation {
    pub label: String,
    pub path: PathBuf,
}

pub fn nav_primary_candidates() -> Vec<OutputLocation> {
    vec![
        OutputLocation {
            label: "MSFS2020 (Microsoft Store)".to_string(),
            path: env::msfs_2020_store_local_state()
                .join("packages")
                .join("tfdidesign-aircraft-md11")
                .join("work")
                .join("Nav-Primary"),
        },
        OutputLocation {
            label: "MSFS2020 (Steam)".to_string(),
            path: env::msfs_2020_steam_root()
                .join("Packages")
                .join("tfdidesign-aircraft-md11")
                .join("work")
                .join("Nav-Primary"),
        },
        OutputLocation {
            label: "MSFS2024 (Microsoft Store)".to_string(),
            path: env::msfs_2024_store_wasm_root()
                .join("MSFS2024")
                .join("tfdidesign-aircraft-md11")
                .join("work")
                .join("Nav-Primary"),
        },
        OutputLocation {
            label: "MSFS2024 (Steam)".to_string(),
            path: env::msfs_2024_steam_wasm_root()
                .join("MSFS2024")
                .join("tfdidesign-aircraft-md11")
                .join("work")
                .join("Nav-Primary"),
        },
    ]
}

pub fn auto_detect_targets() -> Vec<OutputLocation> {
    nav_primary_candidates()
        .into_iter()
        .filter(|location| location.path.exists())
        .collect()
}

pub fn select_output_locations(
    candidates: &[OutputLocation],
    interactive: bool,
) -> Result<Vec<OutputLocation>> {
    if candidates.is_empty() {
        bail!("未检测到有效的 TFDi MD-11 Nav-Primary 目录");
    }
    if candidates.len() == 1 || !interactive {
        return Ok(candidates.to_vec());
    }

    println!("检测到多个 TFDi MD-11 Nav-Primary 目录，请选择要更新的目标:");
    for (idx, location) in candidates.iter().enumerate() {
        println!(
            "  {}) {} ({})",
            idx + 1,
            location.label,
            location.path.display()
        );
    }
    println!("请输入序号（例如 1 或 1,3），或输入 all / 直接回车更新全部:");

    loop {
        let input = prompt::prompt_line("> ")?;
        let input = input.trim();
        if input.is_empty() || input.eq_ignore_ascii_case("all") {
            return Ok(candidates.to_vec());
        }

        let mut selection = Vec::new();
        let mut invalid = false;
        for part in input.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            match part.parse::<usize>() {
                Ok(idx) if idx > 0 && idx <= candidates.len() => {
                    selection.push(candidates[idx - 1].clone());
                }
                _ => {
                    invalid = true;
                    break;
                }
            }
        }

        if !invalid && !selection.is_empty() {
            return Ok(selection);
        }

        println!("无效的选择，请输入逗号分隔的序号或 all。");
    }
}

pub fn resolve_targets(
    explicit_paths: &[PathBuf],
    predetected: Option<Vec<OutputLocation>>,
    interactive: bool,
) -> Result<Vec<OutputLocation>> {
    if !explicit_paths.is_empty() {
        return Ok(explicit_paths
            .iter()
            .cloned()
            .map(|path| OutputLocation {
                label: "手动指定".to_string(),
                path,
            })
            .collect());
    }

    let detected = predetected.unwrap_or_else(auto_detect_targets);
    if !detected.is_empty() {
        return select_output_locations(&detected, interactive);
    }

    if !interactive {
        bail!("未检测到 TFDi MD-11 Nav-Primary 目录，请通过 --tfdi-path 手动指定");
    }

    eprintln!("无法找到 TFDi MD-11 Nav-Primary 目录，请手动指定路径：");
    let path = prompt::prompt_directory("请输入 TFDi MD-11 的 Nav-Primary 目录路径：")?;
    Ok(vec![OutputLocation {
        label: "手动指定".to_string(),
        path,
    }])
}

pub(crate) fn prepare_output_directory(output_dir: &Path) -> Result<()> {
    fs::create_dir_all(output_dir).with_context(|| {
        format!(
            "failed to create output directory: {}",
            output_dir.display()
        )
    })?;
    fs::create_dir_all(output_dir.join("ProcedureLegs")).with_context(|| {
        format!(
            "failed to create ProcedureLegs directory: {}",
            output_dir.display()
        )
    })?;
    Ok(())
}

pub(crate) fn detect_start_terminal_id(output_dir: &Path) -> Result<i64> {
    let procedure_legs_dir = output_dir.join("ProcedureLegs");
    if !procedure_legs_dir.exists() {
        return Ok(1);
    }

    let mut max_terminal_id = 0i64;
    for entry in fs::read_dir(&procedure_legs_dir).with_context(|| {
        format!(
            "failed to read ProcedureLegs directory: {}",
            procedure_legs_dir.display()
        )
    })? {
        let entry = entry.with_context(|| {
            format!(
                "failed to read ProcedureLegs entry: {}",
                procedure_legs_dir.display()
            )
        })?;
        let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(number_text) = file_name
            .strip_prefix("TermID_")
            .and_then(|value| value.strip_suffix(".json"))
        else {
            continue;
        };
        let Ok(value) = number_text.parse::<i64>() else {
            continue;
        };
        max_terminal_id = max_terminal_id.max(value);
    }

    Ok(max_terminal_id + 1)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{detect_start_terminal_id, nav_primary_candidates};

    #[test]
    fn nav_primary_candidates_cover_all_four_msfs_editions() {
        let candidates = nav_primary_candidates();
        assert_eq!(candidates.len(), 4);
        assert!(
            candidates
                .iter()
                .all(|candidate| candidate.path.ends_with("Nav-Primary"))
        );
    }

    #[test]
    fn detects_next_start_terminal_id_from_procedure_legs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("fenix_ndb_tfdi_termid_{nanos}"));
        let proc_dir = dir.join("ProcedureLegs");
        fs::create_dir_all(&proc_dir).expect("create ProcedureLegs");

        assert_eq!(detect_start_terminal_id(&dir).unwrap(), 1);

        fs::write(proc_dir.join("TermID_42.json"), "[]").expect("write TermID_42");
        fs::write(proc_dir.join("TermID_105.json"), "[]").expect("write TermID_105");
        fs::write(proc_dir.join("ignored.json"), "[]").expect("write ignored");

        assert_eq!(detect_start_terminal_id(&dir).unwrap(), 106);

        let _ = fs::remove_dir_all(&dir);
    }
}
