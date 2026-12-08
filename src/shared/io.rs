use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use encoding_rs::GBK;

pub fn to_crlf(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\n', "\r\n")
}

pub fn write_text_file(path: &Path, contents: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("无法确定输出目录: {}", path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("无法创建输出目录 {}", parent.display()))?;
    let temporary = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(OsStr::to_str)
            .unwrap_or("navdata")
    ));
    fs::write(&temporary, to_crlf(contents))
        .with_context(|| format!("无法写入临时文件 {}", temporary.display()))?;
    let swap = path.with_extension(format!(
        "{}.fenix-ndb-swap",
        path.extension()
            .and_then(OsStr::to_str)
            .unwrap_or("navdata")
    ));
    if swap.exists() {
        fs::remove_file(&swap).with_context(|| format!("无法清理旧交换文件 {}", swap.display()))?;
    }
    let had_existing = path.exists();
    if had_existing {
        fs::rename(path, &swap).with_context(|| format!("无法暂存现有文件 {}", path.display()))?;
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        if had_existing {
            let _ = fs::rename(&swap, path);
        }
        return Err(error).with_context(|| format!("无法替换 {}", path.display()));
    }
    if had_existing {
        fs::remove_file(&swap).with_context(|| format!("无法清理交换文件 {}", swap.display()))?;
    }
    Ok(())
}

pub fn read_text_gbk(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("无法读取文件: {}", path.display()))?;
    let (decoded, _, _) = GBK.decode(&bytes);
    Ok(decoded.into_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use encoding_rs::GBK;

    use super::{read_text_gbk, to_crlf};

    #[test]
    fn normalizes_line_endings() {
        assert_eq!(to_crlf("one\ntwo\r\n"), "one\r\ntwo\r\n");
    }

    #[test]
    fn decodes_gbk_text_files() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("fenix_ndb_gbk_{nanos}.csv"));
        let (encoded, _, _) = GBK.encode("航路,中文测试\n");
        fs::write(&path, encoded).expect("write temp gbk file");

        let decoded = read_text_gbk(&path).expect("decode gbk");
        assert_eq!(decoded, "航路,中文测试\n");

        let _ = fs::remove_file(&path);
    }
}
