pub mod route;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use num_traits::ToPrimitive;
use rusqlite::{Connection, params};

use crate::ifly::geomag::magnetic;
use crate::shared::db::{row_opt_f64, row_opt_string, row_string};
use crate::shared::dfd;

#[derive(Clone)]
struct TailAirport {
    icao: String,
    name: String,
    latitude: f64,
    longitude: f64,
    transition_altitude: Option<String>,
    transition_level: Option<String>,
    speed_limit: Option<String>,
}

#[derive(Clone)]
struct RunwayTask {
    airport_name: String,
    icao: String,
    ident: String,
    length: f64,
    latitude: f64,
    longitude: f64,
    true_heading: f64,
    frequency: String,
    elevation: f64,
}

struct NavaidRow {
    ident: String,
    type_code: i64,
    name: String,
    freq: i64,
    usage: String,
    latitude: f64,
    longitude: f64,
}

pub struct PreparedEnrouteData {
    airport_data: String,
    supp_files: Vec<(String, String)>,
    wpnavapt_data: Option<String>,
    wpnavaid_data: Option<String>,
    wpnavfix_data: Option<String>,
    route_data: route::PreparedRouteData,
}

pub fn prepare(conn: &Connection, csv_path: &Path) -> Result<Option<PreparedEnrouteData>> {
    let Some(start_rowid) = start_airport_rowid(conn)? else {
        return Ok(None);
    };
    let tail_airports = load_tail_airports(conn, start_rowid)?;
    if tail_airports.is_empty() {
        println!("未找到对应的机场。");
        return Ok(None);
    }

    Ok(Some(PreparedEnrouteData {
        airport_data: build_airport_data(&tail_airports),
        supp_files: build_supp_files(&tail_airports),
        wpnavapt_data: build_wpnavapt_data(conn, &tail_airports)?,
        wpnavaid_data: build_wpnavaid_data(conn)?,
        wpnavfix_data: build_wpnavfix_data(conn)?,
        route_data: route::prepare_wpnavrte(conn, csv_path)?,
    }))
}

pub fn write_prepared(
    prepared: &PreparedEnrouteData,
    route_file: &Path,
    navdata_path: &Path,
) -> Result<()> {
    write_airport_data(navdata_path, &prepared.airport_data)?;
    write_supp_files(navdata_path, &prepared.supp_files)?;
    write_optional_supplemental_file(
        navdata_path,
        "WPNAVAPT.txt",
        prepared.wpnavapt_data.as_deref(),
    )?;
    write_optional_supplemental_file(
        navdata_path,
        "WPNAVAID.txt",
        prepared.wpnavaid_data.as_deref(),
    )?;
    write_optional_supplemental_file(
        navdata_path,
        "WPNAVFIX.txt",
        prepared.wpnavfix_data.as_deref(),
    )?;

    let generated_route_file = route::write_prepared_wpnavrte(&prepared.route_data, navdata_path)?;
    let checked_routes = route::check_route(route_file, &generated_route_file)?;
    route::insert_and_order_route(route_file, &generated_route_file, checked_routes)?;
    Ok(())
}

fn start_airport_rowid(conn: &Connection) -> Result<Option<i64>> {
    let Some(max_usa) = dfd::area_tail_start_rowid(conn, "tbl_pa_airports")? else {
        println!("未找到对应的机场。");
        return Ok(None);
    };
    Ok(Some(max_usa))
}

fn load_tail_airports(conn: &Connection, after_rowid: i64) -> Result<Vec<TailAirport>> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, airport_name, airport_ref_latitude, airport_ref_longitude, \
         transition_altitude, transition_level, speed_limit \
         FROM tbl_pa_airports WHERE rowid > ?",
    )?;
    let rows = stmt.query_map(params![after_rowid], |row| {
        Ok(TailAirport {
            icao: row.get(0)?,
            name: row_string(row, 1)?,
            latitude: row_opt_f64(row, 2)?.unwrap_or_default(),
            longitude: row_opt_f64(row, 3)?.unwrap_or_default(),
            transition_altitude: row_opt_string(row, 4)?,
            transition_level: row_opt_string(row, 5)?,
            speed_limit: row_opt_string(row, 6)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("读取 tbl_pa_airports 增量机场失败")
}

fn build_airport_data(tail_airports: &[TailAirport]) -> String {
    let mut entries = tail_airports
        .iter()
        .map(|airport| {
            (
                airport.latitude,
                format!(
                    "{}{:>10.6}{:>11.6}",
                    airport.icao, airport.latitude, airport.longitude
                ),
            )
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.0.total_cmp(&right.0));

    let lines = entries
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

fn write_airport_data(navdata_path: &Path, contents: &str) -> Result<()> {
    write_optional_supplemental_file(navdata_path, "AIRPORTS.dat", Some(contents))
}

fn build_supp_files(tail_airports: &[TailAirport]) -> Vec<(String, String)> {
    let mut files = Vec::with_capacity(tail_airports.len());
    for airport in tail_airports {
        let transition_altitude =
            normalized_supp_value(airport.transition_altitude.clone(), "18000");
        let transition_level = normalized_supp_value(airport.transition_level.clone(), "18000");
        let speed_limit = normalized_supp_value(airport.speed_limit.clone(), "250");
        let file_contents = [
            "[Speed_Transition]".to_string(),
            format!("Speed={speed_limit}"),
            "Altitude=10000".to_string(),
            String::new(),
            "[Transition_Altitude]".to_string(),
            format!("Altitude={transition_altitude}"),
            String::new(),
            "[Transition_Level]".to_string(),
            format!("Altitude={transition_level}"),
        ];
        files.push((format!("{}.supp", airport.icao), file_contents.join("\n")));
    }

    files
}

fn normalized_supp_value(value: Option<String>, default: &str) -> String {
    value
        .filter(|value| value.trim().parse::<f64>().is_ok_and(|number| number > 0.0))
        .unwrap_or_else(|| default.to_string())
}

fn write_supp_files(navdata_path: &Path, supp_files: &[(String, String)]) -> Result<()> {
    let output_folder = navdata_path.join("Supplemental").join("Supp");
    fs::create_dir_all(&output_folder)?;
    for (file_name, contents) in supp_files {
        crate::shared::io::write_text_file(&output_folder.join(file_name), contents)?;
    }
    Ok(())
}

type IlsFrequencyKey = (String, String, String);
type RunwayFrequencyKey = (String, String);

struct IlsFrequencyCache {
    by_rwy_and_llz: HashMap<IlsFrequencyKey, String>,
    by_rwy: HashMap<RunwayFrequencyKey, String>,
}

fn build_wpnavapt_data(conn: &Connection, tail_airports: &[TailAirport]) -> Result<Option<String>> {
    let tail_airport_names = tail_airports
        .iter()
        .map(|airport| (airport.icao.as_str(), airport.name.as_str()))
        .collect::<HashMap<_, _>>();
    let ils_cache = load_ils_frequency_cache(conn)?;

    let mut stmt = conn.prepare(
        "SELECT airport_identifier, runway_identifier, runway_true_bearing, runway_length, \
         runway_latitude, runway_longitude, landing_threshold_elevation, llz_identifier \
         FROM tbl_pg_runways",
    )?;
    let runway_rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row_opt_f64(row, 2)?.unwrap_or_default(),
            row_opt_f64(row, 3)?.unwrap_or_default(),
            row_opt_f64(row, 4)?.unwrap_or_default(),
            row_opt_f64(row, 5)?.unwrap_or_default(),
            row_opt_f64(row, 6)?.unwrap_or_default(),
            row_opt_string(row, 7)?,
        ))
    })?;

    let mut tasks = Vec::new();
    for runway_row in runway_rows {
        let (icao, raw_rwy_ident, true_heading, length, latitude, longitude, elevation, llz_ident) =
            runway_row?;
        let Some(&airport_name) = tail_airport_names.get(icao.as_str()) else {
            continue;
        };

        let frequency = llz_ident
            .as_ref()
            .and_then(|llz| {
                ils_cache
                    .by_rwy_and_llz
                    .get(&(icao.clone(), raw_rwy_ident.clone(), llz.clone()))
            })
            .or_else(|| ils_cache.by_rwy.get(&(icao.clone(), raw_rwy_ident.clone())))
            .cloned()
            .unwrap_or_else(|| "000.00".to_string());
        let ident = dfd::strip_runway_prefix(&raw_rwy_ident).to_string();

        tasks.push(RunwayTask {
            airport_name: airport_name.to_string(),
            icao,
            ident,
            length,
            latitude,
            longitude,
            true_heading,
            frequency,
            elevation,
        });
    }

    if tasks.is_empty() {
        println!("未找到需要处理的跑道数据");
        return Ok(None);
    }

    tasks.sort_by(|left, right| {
        left.icao
            .cmp(&right.icao)
            .then(left.ident.cmp(&right.ident))
    });

    let declinations = magnetic::batch_get_magnetic_variations(
        &tasks
            .iter()
            .map(|task| (task.latitude, task.longitude))
            .collect::<Vec<_>>(),
    )?;

    let mut body = String::with_capacity(tasks.len().saturating_mul(72));
    for (task, declination) in tasks.iter().zip(declinations) {
        append_wpnavapt_row(&mut body, task, declination);
    }
    Ok(Some(body))
}

fn append_wpnavapt_row(buffer: &mut String, task: &RunwayTask, declination: f64) {
    let magnetic_heading = (task.true_heading - declination)
        .round()
        .to_i64()
        .unwrap_or_default();
    let runway_length = task.length.round().to_i64().unwrap_or_default();
    let runway_elevation = task.elevation.round().to_i64().unwrap_or_default();
    // iFly reserves three bytes for the runway identifier.
    let runway_ident = fixed_width_text(&task.ident, 3);
    let _ = writeln!(
        buffer,
        "{:<24}{}{runway_ident}{:05}{:03}{:>10.6}{:>11.6}{}{:03}{:05}",
        fixed_width_text(&task.airport_name, 24),
        task.icao,
        runway_length,
        magnetic_heading,
        task.latitude,
        task.longitude,
        task.frequency,
        magnetic_heading,
        runway_elevation,
    );
}

fn load_ils_frequency_cache(conn: &Connection) -> Result<IlsFrequencyCache> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, runway_identifier, llz_identifier, llz_frequency \
         FROM tbl_pi_localizers_glideslopes",
    )?;
    let mut by_rwy_and_llz = HashMap::new();
    let mut by_rwy = HashMap::new();
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row_opt_string(row, 1)?,
            row.get::<_, String>(2)?,
            row_opt_f64(row, 3)?,
        ))
    })?;
    for row in rows {
        let (airport_ident, Some(runway_ident), llz_ident, freq_value) = row? else {
            continue;
        };
        let frequency = freq_value.map_or_else(
            || "000.00".to_string(),
            |freq| format_ils_frequency(dfd::freq_to_packed_bcd(freq)),
        );
        by_rwy
            .entry((airport_ident.clone(), runway_ident.clone()))
            .or_insert_with(|| frequency.clone());
        by_rwy_and_llz
            .entry((airport_ident, runway_ident, llz_ident))
            .or_insert(frequency);
    }
    Ok(IlsFrequencyCache {
        by_rwy_and_llz,
        by_rwy,
    })
}

fn format_ils_frequency(freq: i64) -> String {
    let packed_digits = format!("{freq:X}").parse::<f64>().unwrap_or_default();
    format!("{:.2}", packed_digits / 10_000.0)
}

fn build_wpnavaid_data(conn: &Connection) -> Result<Option<String>> {
    let mut rows = Vec::new();

    if let Some(after_rowid) = dfd::area_tail_start_rowid(conn, "tbl_d_vhfnavaids")? {
        let mut stmt = conn.prepare(
            "SELECT navaid_identifier, navaid_class, navaid_name, navaid_frequency, \
             COALESCE(navaid_latitude, dme_latitude), COALESCE(navaid_longitude, dme_longitude) \
             FROM tbl_d_vhfnavaids WHERE rowid > ?",
        )?;
        let iter = stmt.query_map(params![after_rowid], |row| {
            let class_code = row_string(row, 1)?;
            let (type_code, usage) = dfd::parse_vhf_navaid_class(&class_code);
            let freq = row_opt_f64(row, 3)?.map_or(0, dfd::freq_to_packed_bcd);
            Ok(NavaidRow {
                ident: row.get(0)?,
                type_code,
                name: row_string(row, 2)?,
                freq,
                usage: usage.to_string(),
                latitude: row_opt_f64(row, 4)?.unwrap_or_default(),
                longitude: row_opt_f64(row, 5)?.unwrap_or_default(),
            })
        })?;
        for row in iter {
            rows.push(row?);
        }
    }

    for table in ["tbl_db_enroute_ndbnavaids", "tbl_pn_terminal_ndbnavaids"] {
        let Some(after_rowid) = dfd::area_tail_start_rowid(conn, table)? else {
            continue;
        };
        let query = format!(
            "SELECT navaid_identifier, navaid_class, navaid_name, navaid_frequency, \
             navaid_latitude, navaid_longitude \
             FROM {table} WHERE rowid > ?"
        );
        let mut stmt = conn.prepare(&query)?;
        let iter = stmt.query_map(params![after_rowid], |row| {
            let class_code = row_string(row, 1)?;
            let usage = dfd::parse_ndb_navaid_class(&class_code);
            let freq = row_opt_f64(row, 3)?.map_or(0, dfd::freq_to_packed_bcd);
            Ok(NavaidRow {
                ident: row.get(0)?,
                type_code: 5,
                name: row_string(row, 2)?,
                freq,
                usage: usage.to_string(),
                latitude: row_opt_f64(row, 4)?.unwrap_or_default(),
                longitude: row_opt_f64(row, 5)?.unwrap_or_default(),
            })
        })?;
        for row in iter {
            rows.push(row?);
        }
    }

    if rows.is_empty() {
        println!("未找到对应的导航台。");
        return Ok(None);
    }

    rows.sort_by(|left, right| left.latitude.total_cmp(&right.latitude));

    let mut body = String::new();
    for row in &rows {
        append_navaid_row(&mut body, row);
    }
    Ok((!body.is_empty()).then_some(body))
}

fn build_wpnavfix_data(conn: &Connection) -> Result<Option<String>> {
    let mut rows: Vec<(String, f64, f64)> = Vec::new();

    for table in ["tbl_ea_enroute_waypoints", "tbl_pc_terminal_waypoints"] {
        let Some(after_rowid) = dfd::area_tail_start_rowid(conn, table)? else {
            continue;
        };
        let query = format!(
            "SELECT waypoint_identifier, waypoint_latitude, waypoint_longitude \
             FROM {table} WHERE rowid > ?"
        );
        let mut stmt = conn.prepare(&query)?;
        let iter = stmt.query_map(params![after_rowid], |row| {
            let mut ident: String = row.get(0)?;
            if ident == "AIDW5" {
                ident = "CH050".to_string();
            }
            let latitude = row_opt_f64(row, 1)?.unwrap_or_default();
            let longitude = row_opt_f64(row, 2)?.unwrap_or_default();
            Ok((ident, latitude, longitude))
        })?;
        for row in iter {
            rows.push(row?);
        }
    }

    // Preserve 2610's collocated navaid mirror inside Waypoints tail.
    let collocated_queries = [
        (
            "tbl_d_vhfnavaids",
            "SELECT navaid_identifier, COALESCE(navaid_latitude, dme_latitude), \
             COALESCE(navaid_longitude, dme_longitude) FROM tbl_d_vhfnavaids WHERE rowid > ?",
        ),
        (
            "tbl_db_enroute_ndbnavaids",
            "SELECT navaid_identifier, navaid_latitude, navaid_longitude \
             FROM tbl_db_enroute_ndbnavaids WHERE rowid > ?",
        ),
        (
            "tbl_pn_terminal_ndbnavaids",
            "SELECT navaid_identifier, navaid_latitude, navaid_longitude \
             FROM tbl_pn_terminal_ndbnavaids WHERE rowid > ?",
        ),
    ];
    for (table, query) in collocated_queries {
        let Some(after_rowid) = dfd::area_tail_start_rowid(conn, table)? else {
            continue;
        };
        let mut stmt = conn.prepare(query)?;
        let iter = stmt.query_map(params![after_rowid], |row| {
            let mut ident: String = row.get(0)?;
            if ident == "AIDW5" {
                ident = "CH050".to_string();
            }
            let latitude = row_opt_f64(row, 1)?.unwrap_or_default();
            let longitude = row_opt_f64(row, 2)?.unwrap_or_default();
            Ok((ident, latitude, longitude))
        })?;
        for row in iter {
            rows.push(row?);
        }
    }

    if rows.is_empty() {
        println!("没有足够的记录");
        return Ok(None);
    }

    rows.sort_by(|left, right| left.1.total_cmp(&right.1));

    let mut body = String::new();
    for (ident, latitude, longitude) in rows {
        let _ = writeln!(
            body,
            "{ident:<24}{ident:<5}{latitude:>10.6}{longitude:>11.6}"
        );
    }
    Ok((!body.is_empty()).then_some(body))
}

fn write_optional_supplemental_file(
    navdata_path: &Path,
    file_name: &str,
    contents: Option<&str>,
) -> Result<()> {
    let output_folder = navdata_path.join("Supplemental");
    let output_file = output_folder.join(file_name);
    let Some(contents) = contents.filter(|contents| !contents.trim().is_empty()) else {
        if output_file.exists()
            && fs::read_to_string(&output_file).is_ok_and(|existing| existing.trim().is_empty())
        {
            fs::remove_file(&output_file)
                .with_context(|| format!("无法删除空的增量文件 {}", output_file.display()))?;
        }
        return Ok(());
    };
    fs::create_dir_all(&output_folder)?;
    crate::shared::io::write_text_file(&output_file, contents)?;
    Ok(())
}

fn append_navaid_row(buffer: &mut String, row: &NavaidRow) {
    let type_text = match row.type_code {
        1 => "VOR",
        2 | 4 => "VORD",
        3 => "VOR",
        9 => "DME",
        5 => "NDB",
        7 => "NDBD",
        8 => "ILSD",
        _ => "",
    };
    let frequency = format_ils_frequency(row.freq);
    let final_letter = match row.type_code {
        5 | 7 => 'N',
        8 => 'T',
        _ => match row.usage.chars().last().unwrap_or_default() {
            'B' => 'H',
            'H' => 'U',
            'T' => 'L',
            other => other,
        },
    };
    let _ = writeln!(
        buffer,
        "{:<24}{:<5}{:<4}{:>10.6}{:>11.6}{}{final_letter}",
        fixed_width_text(&row.name, 24),
        row.ident,
        type_text,
        row.latitude,
        row.longitude,
        frequency,
    );
}

fn fixed_width_text(text: &str, len: usize) -> String {
    let truncated = text.chars().take(len).collect::<String>();
    format!("{truncated:<len$}")
}

#[cfg(test)]
mod tests {
    use super::{
        NavaidRow, RunwayTask, append_navaid_row, append_wpnavapt_row, fixed_width_text,
        format_ils_frequency, normalized_supp_value,
    };

    #[test]
    fn decodes_packed_bcd_frequency() {
        assert_eq!(format_ils_frequency(18_055_168), "113.80");
        assert_eq!(format_ils_frequency(53_608_448), "332.00");
    }

    #[test]
    fn serializes_current_ifly_fixed_width_records() {
        let mut navaid = String::new();
        append_navaid_row(
            &mut navaid,
            &NavaidRow {
                ident: "ZFX".to_string(),
                type_code: 3,
                name: "PHOENIX MCMURDO STATION EXTRA".to_string(),
                freq: 18_055_168,
                usage: "H".to_string(),
                latitude: -77.947_422,
                longitude: 166.734_272,
            },
        );
        let navaid = navaid.trim_end_matches('\n');
        assert_eq!(navaid.len(), 61);
        assert!(navaid.starts_with("PHOENIX MCMURDO STATION"));
        assert!(navaid.contains("ZFX  VOR "));
        assert!(navaid.ends_with("113.80U"));

        let mut runway = String::new();
        append_wpnavapt_row(
            &mut runway,
            &RunwayTask {
                airport_name: "JAMES ARMSTRONG RICHARDSON INTERNATIONAL".to_string(),
                icao: "CYWG".to_string(),
                ident: "36".to_string(),
                length: 11_000.0,
                latitude: 49.91,
                longitude: -97.24,
                true_heading: 359.0,
                frequency: "000.00".to_string(),
                elevation: 784.0,
            },
            0.0,
        );
        let runway = runway.trim_end_matches('\n');
        assert_eq!(runway.len(), 74);
        assert!(runway.starts_with("JAMES ARMSTRONG RICHARD"));

        let mut overlong = String::new();
        append_wpnavapt_row(
            &mut overlong,
            &RunwayTask {
                airport_name: "TEST".to_string(),
                icao: "ZXXX".to_string(),
                ident: "18L-EXTENDED".to_string(),
                length: 10_000.0,
                latitude: 1.0,
                longitude: 2.0,
                true_heading: 180.0,
                frequency: "000.00".to_string(),
                elevation: 100.0,
            },
            0.0,
        );
        assert_eq!(overlong.trim_end_matches('\n').len(), 74);
    }

    #[test]
    fn applies_ifly_supp_defaults() {
        assert_eq!(normalized_supp_value(None, "250"), "250");
        assert_eq!(
            normalized_supp_value(Some("0".to_string()), "18000"),
            "18000"
        );
        assert_eq!(
            normalized_supp_value(Some("11800".to_string()), "18000"),
            "11800"
        );
        assert_eq!(
            fixed_width_text("ABCDEFGHIJKLMNOPQRSTUVWXYZ", 24),
            "ABCDEFGHIJKLMNOPQRSTUVWX"
        );
    }

    #[test]
    fn preserves_existing_wpn_file_when_current_batch_has_no_records() {
        let root =
            std::env::temp_dir().join(format!("fenix-ndb-preserve-wpn-{}", std::process::id()));
        let file = root.join("Supplemental").join("WPNAVFIX.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "manual correction\r\n").unwrap();

        super::write_optional_supplemental_file(&root, "WPNAVFIX.txt", None).unwrap();

        let contents = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(contents, "manual correction\r\n");
    }
}
