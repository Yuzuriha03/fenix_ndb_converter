use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::shared::db;

pub fn prompt_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush().context("failed to flush stdout")?;

    let mut input = String::new();
    let bytes_read = io::stdin()
        .read_line(&mut input)
        .context("failed to read input")?;
    if bytes_read == 0 {
        bail!("未检测到标准输入（EOF），无法继续交互式输入");
    }
    Ok(input.trim().to_string())
}

pub fn sanitize_input_path(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['\'', '"', '&', ' '])
        .trim_end_matches(['\'', '"', ' '])
        .to_string()
}

pub fn prompt_path(prompt: &str, expected_suffix: &str) -> Result<PathBuf> {
    let expected_lower = expected_suffix.to_ascii_lowercase();
    loop {
        let raw = prompt_line(prompt)?;
        let path_text = sanitize_input_path(&raw);
        println!("已输入路径：{path_text}");
        let path = PathBuf::from(&path_text);
        if path.exists() && path_text.to_ascii_lowercase().ends_with(&expected_lower) {
            return Ok(path);
        }
        eprintln!("无效的文件路径或不是一个 {expected_suffix} 文件。请重新输入。");
    }
}

pub fn prompt_directory(prompt: &str) -> Result<PathBuf> {
    loop {
        let raw = prompt_line(prompt)?;
        let path_text = sanitize_input_path(&raw);
        println!("已输入路径：{path_text}");
        let path = PathBuf::from(&path_text);
        if path.is_dir() || (!path.exists() && path.parent().is_some_and(std::path::Path::exists)) {
            return Ok(path);
        }
        eprintln!("无效的目录路径，请重新输入。");
    }
}

pub fn prompt_fenix_db_path() -> Result<PathBuf> {
    loop {
        let raw = prompt_line("请输入 Fenix 的 db.s3db 文件路径：")?;
        let path_text = sanitize_input_path(&raw);
        println!("已输入路径：{path_text}");
        let path = PathBuf::from(&path_text);
        match db::open_fenix_connection(&path) {
            Ok(_) => return Ok(path),
            Err(error) => {
                eprintln!("Fenix 数据库无效 ({error})。请重新输入。");
            }
        }
    }
}

pub fn prompt_rte_seg_path() -> Result<PathBuf> {
    loop {
        let raw = prompt_line("请输入 NAIP RTE_SEG.csv 文件路径：")?;
        let path_text = sanitize_input_path(&raw);
        println!("已输入路径：{path_text}");
        let path = PathBuf::from(&path_text);
        let is_csv = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"));
        if path.is_file() && is_csv {
            return Ok(path);
        }
        eprintln!("无效的文件路径或不是一个 .csv 文件。请重新输入。");
    }
}

pub fn countdown_timer(seconds: u64) {
    let mut remaining = seconds;
    while remaining > 0 {
        print!("处理结束，程序将在 {remaining} 秒钟后关闭\r");
        let _ = io::stdout().flush();
        thread::sleep(Duration::from_secs(1));
        remaining -= 1;
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::sanitize_input_path;

    #[test]
    fn sanitizes_powershell_and_quoted_paths() {
        assert_eq!(
            sanitize_input_path("  & 'C:\\NavData\\db.s3db'  "),
            "C:\\NavData\\db.s3db"
        );
        assert_eq!(
            sanitize_input_path("\"D:\\Data\\RTE_SEG.csv\""),
            "D:\\Data\\RTE_SEG.csv"
        );
        assert_eq!(
            sanitize_input_path("  /tmp/RTE_SEG.csv  "),
            "/tmp/RTE_SEG.csv"
        );
    }
}
