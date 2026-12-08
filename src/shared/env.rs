use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub fn expand_env(input: &str) -> PathBuf {
    let env_map: HashMap<String, String> = std::env::vars()
        .map(|(name, value)| (name.to_ascii_lowercase(), value))
        .collect();
    expand_env_with_map(input, &env_map)
}

fn expand_env_with_map(input: &str, env_map: &HashMap<String, String>) -> PathBuf {
    let mut output = String::with_capacity(input.len());
    let mut remaining = input;

    while let Some(start) = remaining.find('%') {
        output.push_str(&remaining[..start]);
        let placeholder = &remaining[start + 1..];
        let Some(end) = placeholder.find('%') else {
            output.push_str(&remaining[start..]);
            return PathBuf::from(output);
        };

        let variable_name = &placeholder[..end];
        if variable_name.is_empty() {
            output.push('%');
        } else if let Some(value) = env_map.get(&variable_name.to_ascii_lowercase()) {
            output.push_str(value);
        } else {
            output.push('%');
            output.push_str(variable_name);
            output.push('%');
        }

        remaining = &placeholder[end + 1..];
    }

    output.push_str(remaining);
    PathBuf::from(output)
}

pub fn msfs_2020_store_local_state() -> PathBuf {
    expand_env(r"%LocalAppData%\Packages\Microsoft.FlightSimulator_8wekyb3d8bbwe\LocalState")
}

pub fn msfs_2020_store_user_cfg() -> PathBuf {
    expand_env(
        r"%LocalAppData%\Packages\Microsoft.FlightSimulator_8wekyb3d8bbwe\LocalCache\UserCfg.opt",
    )
}

pub fn msfs_2020_steam_root() -> PathBuf {
    expand_env(r"%AppData%\Microsoft Flight Simulator")
}

pub fn msfs_2020_steam_user_cfg(appdata: &Path) -> PathBuf {
    appdata
        .join("Microsoft Flight Simulator")
        .join("UserCfg.opt")
}

pub fn msfs_2024_store_wasm_root() -> PathBuf {
    expand_env(r"%LocalAppData%\Packages\Microsoft.Limitless_8wekyb3d8bbwe\LocalState\WASM")
}

pub fn msfs_2024_steam_wasm_root() -> PathBuf {
    expand_env(r"%AppData%\Microsoft Flight Simulator 2024\WASM")
}

pub fn read_msfs_installed_packages_path(cfg_path: &Path) -> Result<Option<PathBuf>> {
    if !cfg_path.exists() {
        return Ok(None);
    }

    let contents =
        fs::read_to_string(cfg_path).with_context(|| format!("无法读取 {}", cfg_path.display()))?;
    Ok(contents
        .lines()
        .find(|line| line.contains("InstalledPackagesPath"))
        .and_then(extract_quoted_value)
        .map(PathBuf::from))
}

fn extract_quoted_value(line: &str) -> Option<String> {
    let start = line.find('"')?;
    let rest = &line[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{expand_env_with_map, msfs_2020_steam_user_cfg, read_msfs_installed_packages_path};

    #[test]
    fn steam_user_cfg_does_not_duplicate_roaming() {
        assert_eq!(
            msfs_2020_steam_user_cfg(Path::new(r"C:\Users\pilot\AppData\Roaming")),
            Path::new(r"C:\Users\pilot\AppData\Roaming")
                .join("Microsoft Flight Simulator")
                .join("UserCfg.opt")
        );
    }

    #[test]
    fn expands_windows_style_env_vars_case_insensitively() {
        let mut map = HashMap::new();
        map.insert(
            "localappdata".to_string(),
            r"C:\Users\pilot\AppData\Local".to_string(),
        );
        assert_eq!(
            expand_env_with_map(r"%LocalAppData%\Packages\Test", &map),
            PathBuf::from(r"C:\Users\pilot\AppData\Local\Packages\Test")
        );
        assert_eq!(
            expand_env_with_map(r"%MISSING%\Packages", &map),
            PathBuf::from(r"%MISSING%\Packages")
        );
    }

    #[test]
    fn reads_installed_packages_path_from_user_cfg() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let cfg_path = std::env::temp_dir().join(format!("fenix_ndb_usercfg_{nanos}.opt"));
        fs::write(
            &cfg_path,
            "Version 66\nInstalledPackagesPath \"D:\\MSFS\\Packages\"\n",
        )
        .expect("write temp UserCfg.opt");

        let parsed = read_msfs_installed_packages_path(&cfg_path).expect("read UserCfg.opt");
        assert_eq!(parsed, Some(PathBuf::from(r"D:\MSFS\Packages")));

        let _ = fs::remove_file(&cfg_path);
    }
}
