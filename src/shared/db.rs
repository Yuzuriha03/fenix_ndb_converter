use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use anyhow::{Context, Result, bail};
use num_traits::ToPrimitive;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, types::ValueRef};

pub const REQUIRED_TABLES: &[&str] = &[
    "tbl_as_grid_mora",
    "tbl_d_vhfnavaids",
    "tbl_db_enroute_ndbnavaids",
    "tbl_ea_enroute_waypoints",
    "tbl_ep_holdings",
    "tbl_er_enroute_airways",
    "tbl_eu_enroute_airway_restriction",
    "tbl_ev_enroute_communication",
    "tbl_hdr_header",
    "tbl_pa_airports",
    "tbl_pb_gates",
    "tbl_pc_terminal_waypoints",
    "tbl_pd_sids",
    "tbl_pe_stars",
    "tbl_pf_iaps",
    "tbl_pg_runways",
    "tbl_pi_localizers_glideslopes",
    "tbl_pm_localizer_marker",
    "tbl_pn_terminal_ndbnavaids",
    "tbl_pp_pathpoint",
    "tbl_ps_airport_msa",
    "tbl_pt_gls",
    "tbl_pv_airport_communication",
    "tbl_tc_cruising_tables",
    "tbl_uc_controlled_airspace",
    "tbl_uf_fir_uir",
    "tbl_ur_restrictive_airspace",
];

pub fn configure_read_connection(conn: &Connection) {
    // Best-effort read tuning; ignore unsupported pragmas on some SQLite builds.
    let _ = conn.pragma_update(None, "cache_size", -200_000i64);
    let _ = conn.pragma_update(None, "temp_store", "MEMORY");
    let _ = conn.pragma_update(None, "mmap_size", 256_i64 * 1024 * 1024);
}

pub fn validate_required_tables(conn: &Connection) -> Result<()> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .context("无法读取数据库表结构")?;
    let table_iter = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .context("无法遍历数据库表列表")?;

    let mut tables = HashSet::new();
    for table in table_iter {
        tables.insert(table?.to_ascii_lowercase());
    }

    let missing: Vec<&str> = REQUIRED_TABLES
        .iter()
        .copied()
        .filter(|name| !tables.contains(&name.to_ascii_lowercase()))
        .collect();
    if !missing.is_empty() {
        bail!(
            "所读取文件不是 Fenix 数据库格式，缺少表: {}",
            missing.join(", ")
        );
    }

    Ok(())
}

pub fn open_fenix_connection_unchecked(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let escaped_path = path
        .to_string_lossy()
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    let conn = Connection::open_with_flags(format!("file:{escaped_path}?immutable=1"), flags)
        .with_context(|| format!("无法以只读方式连接数据库: {}", path.display()))?;
    configure_read_connection(&conn);
    Ok(conn)
}

pub fn open_fenix_connection(path: &Path) -> Result<Connection> {
    if !path.exists() {
        bail!("数据库文件不存在: {}", path.display());
    }
    if !path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("s3db"))
    {
        bail!("不是有效的 s3db 文件: {}", path.display());
    }

    let conn = open_fenix_connection_unchecked(path)?;
    validate_required_tables(&conn)?;
    Ok(conn)
}

pub fn read_fenix_airac_cycle(conn: &Connection) -> Result<String> {
    let cycle = conn
        .query_row("SELECT cycle FROM tbl_hdr_header LIMIT 1", [], |row| {
            row_opt_string(row, 0)
        })
        .optional()
        .context("无法读取 Fenix tbl_hdr_header.cycle")?
        .flatten()
        .context("Fenix tbl_hdr_header 缺少 cycle")?;
    fenix_airac_cycle(&cycle)
}

pub fn row_opt_string(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    let value = row.get_ref(idx)?;
    Ok(value_ref_to_string(value))
}

pub fn row_string(row: &Row<'_>, idx: usize) -> rusqlite::Result<String> {
    Ok(row_opt_string(row, idx)?.unwrap_or_default())
}

pub fn row_opt_f64(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<f64>> {
    let value = row.get_ref(idx)?;
    Ok(match value {
        ValueRef::Real(value) => Some(value),
        ValueRef::Integer(value) => value.to_f64(),
        ValueRef::Text(value) => std::str::from_utf8(value)
            .ok()
            .and_then(|text| text.parse().ok()),
        ValueRef::Null | ValueRef::Blob(_) => None,
    })
}

pub fn row_opt_i64(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<i64>> {
    let value = row.get_ref(idx)?;
    Ok(match value {
        ValueRef::Integer(value) => Some(value),
        ValueRef::Real(value) => value.round().to_i64(),
        ValueRef::Text(value) => std::str::from_utf8(value)
            .ok()
            .and_then(|text| text.parse().ok()),
        ValueRef::Null | ValueRef::Blob(_) => None,
    })
}

pub fn opt_string_from_f64(value: Option<f64>) -> Option<String> {
    value.map(trimmed_float)
}

pub fn trimmed_float(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn value_ref_to_string(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Integer(value) => Some(value.to_string()),
        ValueRef::Real(value) => Some(trimmed_float(value)),
        ValueRef::Text(value) => Some(String::from_utf8_lossy(value).to_string()),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

/// Extract the four-digit AIRAC cycle from Fenix's `tbl_hdr_header.cycle`.
///
/// Current Fenix datasets may append a revision marker such as `n1` to the
/// actual cycle (`2608n1`). iFly's metadata accepts the four-digit cycle only.
pub fn fenix_airac_cycle(cycle_name: &str) -> Result<String> {
    let cycle_name = cycle_name.trim();
    let Some((cycle, suffix)) = cycle_name
        .get(..4)
        .zip(cycle_name.get(4..))
        .filter(|(cycle, _)| cycle.chars().all(|character| character.is_ascii_digit()))
    else {
        bail!("Fenix AIRAC cycle 无效: {cycle_name:?}");
    };

    if !suffix.is_empty()
        && (!suffix
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_alphabetic())
            || !suffix
                .chars()
                .all(|character| character.is_ascii_alphanumeric()))
    {
        bail!("Fenix AIRAC cycle 无效: {cycle_name:?}");
    }

    Ok(cycle.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rusqlite::Connection;

    use super::{
        REQUIRED_TABLES, fenix_airac_cycle, open_fenix_connection, read_fenix_airac_cycle,
        validate_required_tables,
    };

    fn unique_temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("fenix_ndb_db_test_{name}_{nanos}.s3db"))
    }

    #[test]
    fn validates_minimal_fenix_schema() {
        let db_path = unique_temp_path("valid");
        {
            let conn = Connection::open(&db_path).expect("create temp s3db");
            for table in REQUIRED_TABLES {
                conn.execute_batch(&format!("CREATE TABLE {table} (dummy INTEGER);"))
                    .expect("create table");
            }
            validate_required_tables(&conn).expect("schema should validate");
        }
        let reopened = open_fenix_connection(&db_path).expect("open valid s3db");
        drop(reopened);
        let _ = fs::remove_file(&db_path);
    }

    #[test]
    fn rejects_missing_required_table() {
        let conn = Connection::open_in_memory().expect("in-memory sqlite");
        for table in REQUIRED_TABLES
            .iter()
            .copied()
            .filter(|name| *name != "tbl_er_enroute_airways")
        {
            conn.execute_batch(&format!("CREATE TABLE {table} (dummy INTEGER);"))
                .expect("create table");
        }
        let error =
            validate_required_tables(&conn).expect_err("missing tbl_er_enroute_airways must fail");
        assert!(error.to_string().contains("tbl_er_enroute_airways"));
    }

    #[test]
    fn rejects_non_s3db_extension() {
        let txt_path = unique_temp_path("wrong_ext").with_extension("txt");
        fs::write(&txt_path, b"").expect("create temp txt");
        let error = open_fenix_connection(&txt_path).expect_err("non-s3db must fail");
        assert!(error.to_string().contains("s3db"));
        let _ = fs::remove_file(&txt_path);

        let db3_path = unique_temp_path("legacy_ext").with_extension("db3");
        fs::write(&db3_path, b"").expect("create temp db3");
        let error = open_fenix_connection(&db3_path).expect_err("legacy db3 must fail");
        assert!(error.to_string().contains("s3db"));
        let _ = fs::remove_file(&db3_path);
    }

    #[test]
    fn extracts_airac_cycle_from_fenix_revision_suffix() {
        assert_eq!(fenix_airac_cycle("2608").unwrap(), "2608");
        assert_eq!(fenix_airac_cycle("2608n1").unwrap(), "2608");
        assert_eq!(fenix_airac_cycle(" 2608A2 ").unwrap(), "2608");
        assert!(fenix_airac_cycle("2608-1").is_err());
        assert!(fenix_airac_cycle("26n8").is_err());
        assert!(fenix_airac_cycle("26081").is_err());
    }

    #[test]
    fn reads_airac_cycle_from_dfd_header() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tbl_hdr_header (cycle TEXT);
             INSERT INTO tbl_hdr_header (cycle) VALUES ('2612');",
        )
        .unwrap();
        assert_eq!(read_fenix_airac_cycle(&conn).unwrap(), "2612");

        conn.execute_batch("UPDATE tbl_hdr_header SET cycle = '2612n1';")
            .unwrap();
        assert_eq!(read_fenix_airac_cycle(&conn).unwrap(), "2612");
    }
}
