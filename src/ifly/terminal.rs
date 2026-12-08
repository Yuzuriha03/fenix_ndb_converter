use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use geographiclib_rs::{Geodesic, InverseGeodesic};
use num_traits::ToPrimitive;
use rusqlite::{Connection, params};

use crate::shared::db::{
    opt_string_from_f64, read_fenix_airac_cycle, row_opt_f64, row_opt_i64, row_opt_string,
    row_string, trimmed_float,
};
use crate::shared::dfd;

type SharedText = Arc<str>;

#[derive(Clone, Debug)]
struct Airport {
    id: i64,
    icao: SharedText,
}

#[derive(Clone, Debug)]
struct Runway {
    latitude: f64,
    longitude: f64,
    elevation: Option<f64>,
}

#[derive(Clone, Debug)]
struct TerminalLegExRow {
    is_fly_over: Option<i64>,
    speed_limit: Option<String>,
    speed_limit_description: Option<String>,
}

#[derive(Clone, Debug)]
struct Waypoint {
    ident: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Clone, Debug)]
struct RawDfdLeg {
    airport_ident: String,
    proc_ident: String,
    route_type: String,
    transition: Option<String>,
    path_termination: String,
    wpt_ident: Option<String>,
    wpt_ref_table: Option<String>,
    wpt_lat: Option<f64>,
    wpt_lon: Option<f64>,
    turn_dir: Option<String>,
    nav_ident: Option<String>,
    nav_ref_table: Option<String>,
    theta: Option<f64>,
    rho: Option<f64>,
    course: Option<f64>,
    distance_time: Option<f64>,
    route_dist_hold_time: Option<String>,
    alt_desc: Option<String>,
    alt1: Option<i64>,
    alt2: Option<i64>,
    vertical_angle: Option<f64>,
    wpt_desc_code: Option<String>,
    speed_limit: Option<i64>,
    speed_limit_desc: Option<String>,
    center_ref_table: Option<String>,
    center_lat: Option<f64>,
    center_lon: Option<f64>,
}

#[derive(Clone, Debug)]
struct NormalizedDfdLeg {
    type_code: String,
    transition: String,
    track_code: Option<String>,
    wpt_ident: Option<String>,
    wpt_lat: Option<f64>,
    wpt_lon: Option<f64>,
    turn_dir: Option<String>,
    nav_ident: Option<String>,
    nav_bear: Option<String>,
    nav_dist: Option<String>,
    course: Option<String>,
    distance: Option<String>,
    alt: Option<String>,
    vnav: Option<f64>,
    is_fly_over: i64,
    speed_limit: Option<String>,
    speed_limit_description: Option<String>,
    center_lat: Option<f64>,
    center_lon: Option<f64>,
}

#[derive(Clone, Debug)]
struct LoadedDfdProcedure {
    proc_code: String,
    icao: SharedText,
    name: SharedText,
    rwy: Option<SharedText>,
    legs: Vec<NormalizedDfdLeg>,
}

#[derive(Clone, Debug)]
struct MergedLeg {
    airport_id: i64,
    icao: SharedText,
    proc_code: String,
    rwy: Option<SharedText>,
    terminal: SharedText,
    type_code: String,
    transition: String,
    leg: Option<String>,
    turn_direction: Option<String>,
    name: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    frequency: Option<String>,
    nav_bear: Option<String>,
    nav_dist: Option<String>,
    heading: Option<String>,
    dist: Option<String>,
    cross_this_point: Option<String>,
    altitude: Option<String>,
    map: Option<i64>,
    slope: Option<f64>,
    speed: Option<String>,
    center_lat: Option<f64>,
    center_lon: Option<f64>,
}

#[derive(Clone, Debug)]
struct ListRow {
    proc_code: String,
    icao: String,
    name: String,
    rwy: Option<String>,
}

#[derive(Clone)]
struct ProcedureListEntry {
    name: String,
    rwy: String,
    seq: usize,
}

#[derive(Default)]
struct ExistingProcedureList {
    entries: Vec<ProcedureListEntry>,
    map: HashMap<(String, String), usize>,
    procedures: HashMap<String, HashSet<String>>,
    next_seq: usize,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TerminalFileKey {
    icao: String,
    proc_code: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TerminalSectionKey {
    transition: String,
    via: String,
}

struct IndexedTerminalFileRows<'a> {
    section_keys: Vec<TerminalSectionKey>,
    ordered_rows: Vec<(usize, &'a MergedLeg)>,
}

struct TerminalWriteResult {
    files: Vec<PendingTerminalFile>,
}

struct PendingTerminalFile {
    file_key: TerminalFileKey,
    path: PathBuf,
    base_contents: String,
    copy_source: Option<PathBuf>,
    missing_detail_sections: Vec<usize>,
    must_write: bool,
}

enum PendingTerminalBuild {
    Skip,
    Pending(PendingTerminalFile),
}

enum CoordinateNameLookup<'a> {
    Single(&'a str),
    Multiple,
}

pub struct PreparedTerminalData {
    merged_data: Vec<MergedLeg>,
    list_rows: Vec<ListRow>,
    revision: String,
}

pub fn prepare(
    conn: &Connection,
    terminal_range: Option<(i64, Option<i64>)>,
) -> Result<PreparedTerminalData> {
    let airports = load_airports(conn)?;
    let (runways_by_airport_and_ident, runways_by_airport_ident) = load_runways(conn, &airports)?;
    let procedures = load_dfd_procedures(conn, terminal_range, &runways_by_airport_ident)?;
    let merged_data = if airports.is_empty() || procedures.is_empty() {
        Vec::new()
    } else {
        let waypoints = load_all_waypoints(conn)?;
        generate_merged_data(
            &airports,
            &runways_by_airport_and_ident,
            &waypoints,
            &procedures,
        )
    };
    let list_rows = build_terminal_list_rows(&procedures, &merged_data);
    let revision = get_revision_code_from_config(conn)?;
    Ok(PreparedTerminalData {
        merged_data,
        list_rows,
        revision,
    })
}

impl PreparedTerminalData {
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

pub fn write_prepared(prepared: &PreparedTerminalData, navdata_path: &Path) -> Result<()> {
    let permanent_path = navdata_path.join("Permanent");

    let merged_rows_by_file = group_merged_rows_by_file(&prepared.merged_data);

    let write_result = write_terminal_lists(
        &prepared.list_rows,
        &merged_rows_by_file,
        &permanent_path,
        navdata_path,
    )?;

    for pending_file in write_result.files {
        write_terminal_file(pending_file, &merged_rows_by_file)?;
    }

    Ok(())
}

fn group_merged_rows_by_file<'a>(
    merged_rows: &'a [MergedLeg],
) -> HashMap<TerminalFileKey, IndexedTerminalFileRows<'a>> {
    let mut grouped: HashMap<TerminalFileKey, IndexedTerminalFileRows<'a>> = HashMap::new();
    for row in merged_rows {
        let file_key = merged_leg_file_key(row);
        let section_key = merged_leg_section_key(row);
        let indexed = grouped
            .entry(file_key)
            .or_insert_with(|| IndexedTerminalFileRows {
                section_keys: Vec::new(),
                ordered_rows: Vec::new(),
            });
        let section_index = if let Some(section_index) = indexed
            .section_keys
            .iter()
            .position(|candidate| candidate == &section_key)
        {
            section_index
        } else {
            indexed.section_keys.push(section_key);
            indexed.section_keys.len() - 1
        };
        indexed.ordered_rows.push((section_index, row));
    }
    grouped
}

fn generate_merged_data(
    airport_by_icao: &HashMap<String, Airport>,
    runways_by_airport_and_ident: &HashMap<(i64, String), Runway>,
    waypoints: &HashMap<i64, Waypoint>,
    procedures: &[LoadedDfdProcedure],
) -> Vec<MergedLeg> {
    let total_legs = procedures.iter().map(|proc_def| proc_def.legs.len()).sum();
    let mut merged_rows = Vec::with_capacity(total_legs);

    for procedure in procedures {
        let Some(airport) = airport_by_icao.get(procedure.icao.as_ref()) else {
            continue;
        };

        for leg in &procedure.legs {
            let ex = TerminalLegExRow {
                is_fly_over: Some(leg.is_fly_over),
                speed_limit: leg.speed_limit.clone(),
                speed_limit_description: leg.speed_limit_description.clone(),
            };
            let speed = build_speed_limit(Some(&ex));
            let cross_this_point = build_cross_this_point(Some(&ex));

            merged_rows.push(MergedLeg {
                airport_id: airport.id,
                icao: airport.icao.clone(),
                proc_code: procedure.proc_code.clone(),
                rwy: procedure.rwy.clone(),
                terminal: procedure.name.clone(),
                type_code: leg.type_code.clone(),
                transition: leg.transition.clone(),
                leg: leg.track_code.clone(),
                turn_direction: leg.turn_dir.clone(),
                name: leg.wpt_ident.clone(),
                latitude: leg.wpt_lat,
                longitude: leg.wpt_lon,
                frequency: leg.nav_ident.clone(),
                nav_bear: leg.nav_bear.clone(),
                nav_dist: leg.nav_dist.clone(),
                heading: leg.course.clone(),
                dist: leg.distance.clone(),
                cross_this_point,
                altitude: leg.alt.clone(),
                map: None,
                slope: leg.vnav,
                speed,
                center_lat: leg.center_lat,
                center_lon: leg.center_lon,
            });
        }
    }

    apply_map_logic(&mut merged_rows, waypoints, runways_by_airport_and_ident);
    apply_terminal_post_processing(&mut merged_rows);
    merged_rows
}

fn load_airports(conn: &Connection) -> Result<HashMap<String, Airport>> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier FROM tbl_pa_airports \
         WHERE airport_identifier IN ('OPGT', 'VHHX') \
         OR SUBSTR(airport_identifier, 1, 2) IN ('ZB', 'ZG', 'ZH', 'ZJ', 'ZL', 'ZP', 'ZS', 'ZU', 'ZW', 'ZY')",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut by_icao = HashMap::new();
    for (index, row) in rows.enumerate() {
        let icao: SharedText = row?.into();
        let id = i64::try_from(index + 1).unwrap_or(i64::MAX);
        by_icao
            .entry(icao.to_string())
            .or_insert(Airport { id, icao });
    }
    Ok(by_icao)
}

type RunwayLookupTuple = (HashMap<(i64, String), Runway>, HashMap<String, Vec<String>>);

fn load_runways(
    conn: &Connection,
    airport_by_icao: &HashMap<String, Airport>,
) -> Result<RunwayLookupTuple> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, runway_identifier, runway_latitude, runway_longitude, \
         landing_threshold_elevation FROM tbl_pg_runways",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row_string(row, 1)?,
            row_opt_f64(row, 2)?.unwrap_or_default(),
            row_opt_f64(row, 3)?.unwrap_or_default(),
            row_opt_f64(row, 4)?,
        ))
    })?;
    let mut by_airport_and_ident = HashMap::new();
    let mut by_airport_raw: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let (airport_ident, raw_ident, latitude, longitude, elevation) = row?;
        by_airport_raw
            .entry(airport_ident.clone())
            .or_default()
            .push(raw_ident.clone());
        if let Some(airport) = airport_by_icao.get(&airport_ident) {
            let ident = dfd::strip_runway_prefix(&raw_ident).to_string();
            by_airport_and_ident.insert(
                (airport.id, ident),
                Runway {
                    latitude,
                    longitude,
                    elevation,
                },
            );
        }
    }
    Ok((by_airport_and_ident, by_airport_raw))
}

fn load_all_waypoints(conn: &Connection) -> Result<HashMap<i64, Waypoint>> {
    let mut waypoints = HashMap::new();
    let mut next_id = 1i64;
    let queries = [
        "SELECT waypoint_identifier, waypoint_latitude, waypoint_longitude \
         FROM tbl_ea_enroute_waypoints",
        "SELECT waypoint_identifier, waypoint_latitude, waypoint_longitude \
         FROM tbl_pc_terminal_waypoints",
        "SELECT navaid_identifier, COALESCE(navaid_latitude, dme_latitude), \
         COALESCE(navaid_longitude, dme_longitude) FROM tbl_d_vhfnavaids",
        "SELECT navaid_identifier, navaid_latitude, navaid_longitude \
         FROM tbl_db_enroute_ndbnavaids",
        "SELECT navaid_identifier, navaid_latitude, navaid_longitude \
         FROM tbl_pn_terminal_ndbnavaids",
    ];
    for query in queries {
        let mut stmt = conn.prepare(query)?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row_opt_f64(row, 1)?,
                row_opt_f64(row, 2)?,
            ))
        })?;
        for row in rows {
            let (ident, Some(latitude), Some(longitude)) = row? else {
                continue;
            };
            waypoints.insert(
                next_id,
                Waypoint {
                    ident,
                    latitude,
                    longitude,
                },
            );
            next_id += 1;
        }
    }
    Ok(waypoints)
}

fn load_dfd_procedures(
    conn: &Connection,
    terminal_range: Option<(i64, Option<i64>)>,
    runways_by_airport_ident: &HashMap<String, Vec<String>>,
) -> Result<Vec<LoadedDfdProcedure>> {
    const TABLES: [(&str, &str); 3] = [
        ("tbl_pd_sids", "2"),
        ("tbl_pe_stars", "1"),
        ("tbl_pf_iaps", "3"),
    ];

    let mut procedures = Vec::new();
    if terminal_range.is_none() {
        let mut found_any_anchor = false;
        for (table, proc_code) in TABLES {
            let Some(after_rowid) = dfd::area_tail_start_rowid(conn, table)? else {
                continue;
            };
            found_any_anchor = true;
            let raw_legs = fetch_dfd_procedure_legs(conn, table, Some(after_rowid))?;
            append_grouped_procedures(
                &mut procedures,
                proc_code,
                raw_legs,
                runways_by_airport_ident,
            );
        }
        if !found_any_anchor {
            bail!("未找到 Terminal 增量锚点 (area_code='USA')；请显式指定 ID 范围");
        }
        return Ok(procedures);
    }

    for (table, proc_code) in TABLES {
        let raw_legs = fetch_dfd_procedure_legs(conn, table, None)?;
        append_grouped_procedures(
            &mut procedures,
            proc_code,
            raw_legs,
            runways_by_airport_ident,
        );
    }

    let Some((start_id, requested_end)) = terminal_range else {
        return Ok(procedures);
    };
    let max_id = i64::try_from(procedures.len()).unwrap_or(i64::MAX);
    if max_id == 0 || start_id > max_id {
        return Ok(Vec::new());
    }
    let end_id = requested_end.unwrap_or(max_id);
    if end_id > max_id {
        bail!("结束 TerminalID({end_id})大于数据库最大 ID({max_id})");
    }

    let start_idx = usize::try_from((start_id - 1).max(0)).unwrap_or(0);
    let end_idx = usize::try_from(end_id)
        .unwrap_or(procedures.len())
        .min(procedures.len());
    if start_idx >= end_idx {
        return Ok(Vec::new());
    }
    Ok(procedures[start_idx..end_idx].to_vec())
}

fn fetch_dfd_procedure_legs(
    conn: &Connection,
    table: &str,
    after_rowid: Option<i64>,
) -> Result<Vec<RawDfdLeg>> {
    let filter = if after_rowid.is_some() {
        " WHERE rowid > ?"
    } else {
        ""
    };
    let sql = format!(
        "SELECT airport_identifier, procedure_identifier, route_type, transition_identifier, \
         path_termination, waypoint_identifier, waypoint_ref_table, waypoint_latitude, \
         waypoint_longitude, turn_direction, recommended_navaid, recommended_navaid_ref_table, \
         theta, rho, course, distance_time, route_distance_holding_distance_time, \
         altitude_description, altitude1, altitude2, vertical_angle, \
         waypoint_description_code, speed_limit, speed_limit_description, \
         center_waypoint_ref_table, center_waypoint_latitude, center_waypoint_longitude \
         FROM {table}{filter}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<RawDfdLeg> {
        Ok(RawDfdLeg {
            airport_ident: row.get(0)?,
            proc_ident: row.get(1)?,
            route_type: row.get(2)?,
            transition: row_opt_string(row, 3)?,
            path_termination: row.get(4)?,
            wpt_ident: row_opt_string(row, 5)?,
            wpt_ref_table: row_opt_string(row, 6)?,
            wpt_lat: row_opt_f64(row, 7)?,
            wpt_lon: row_opt_f64(row, 8)?,
            turn_dir: row_opt_string(row, 9)?,
            nav_ident: row_opt_string(row, 10)?,
            nav_ref_table: row_opt_string(row, 11)?,
            theta: row_opt_f64(row, 12)?,
            rho: row_opt_f64(row, 13)?,
            course: row_opt_f64(row, 14)?,
            distance_time: row_opt_f64(row, 15)?,
            route_dist_hold_time: row_opt_string(row, 16)?,
            alt_desc: row_opt_string(row, 17)?,
            alt1: row_opt_i64(row, 18)?,
            alt2: row_opt_i64(row, 19)?,
            vertical_angle: row_opt_f64(row, 20)?,
            wpt_desc_code: row_opt_string(row, 21)?,
            speed_limit: row_opt_i64(row, 22)?,
            speed_limit_desc: row_opt_string(row, 23)?,
            center_ref_table: row_opt_string(row, 24)?,
            center_lat: row_opt_f64(row, 25)?,
            center_lon: row_opt_f64(row, 26)?,
        })
    };

    if let Some(rowid) = after_rowid {
        let rows = stmt.query_map(params![rowid], map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    } else {
        let rows = stmt.query_map([], map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn append_grouped_procedures(
    out: &mut Vec<LoadedDfdProcedure>,
    proc_code: &str,
    raw_legs: Vec<RawDfdLeg>,
    runways_by_airport_ident: &HashMap<String, Vec<String>>,
) {
    let mut groups: Vec<(String, String, Vec<RawDfdLeg>)> = Vec::new();
    let mut index_by_key: HashMap<(String, String), usize> = HashMap::new();

    for leg in raw_legs {
        let key = (leg.airport_ident.clone(), leg.proc_ident.clone());
        if let Some(&idx) = index_by_key.get(&key) {
            groups[idx].2.push(leg);
        } else {
            let idx = groups.len();
            index_by_key.insert(key, idx);
            groups.push((leg.airport_ident.clone(), leg.proc_ident.clone(), vec![leg]));
        }
    }

    for (icao, proc_name, legs) in groups {
        let airport_runways = runways_by_airport_ident
            .get(&icao)
            .map_or(&[][..], Vec::as_slice);
        out.push(normalize_grouped_procedure(
            proc_code,
            &icao,
            &proc_name,
            &legs,
            airport_runways,
        ));
    }
}

fn normalize_grouped_procedure(
    proc_code: &str,
    icao: &str,
    proc_name: &str,
    raw_legs: &[RawDfdLeg],
    airport_runways: &[String],
) -> LoadedDfdProcedure {
    let mut normalized_legs = Vec::with_capacity(raw_legs.len());
    let mut distinct_rwys = Vec::new();
    let mut fallback_pg_ident: Option<&str> = None;

    type TransitionGroup<'a> = (Vec<String>, Vec<&'a RawDfdLeg>);
    let mut transition_groups: Vec<TransitionGroup<'_>> = Vec::new();
    let mut group_indices: HashMap<(String, String), usize> = HashMap::new();

    for raw in raw_legs {
        if fallback_pg_ident.is_none() && raw.wpt_ref_table.as_deref() == Some("PG") {
            fallback_pg_ident = raw.wpt_ident.as_deref();
        }
        let raw_trans = raw.transition.as_deref().map(str::trim).unwrap_or_default();
        let effective_key = if raw_trans.is_empty() {
            if proc_code != "3" && matches!(raw.route_type.as_str(), "2" | "5") {
                "ALL".to_string()
            } else {
                String::new()
            }
        } else {
            raw_trans.to_string()
        };

        let key = (raw.route_type.clone(), effective_key.clone());
        if let Some(&idx) = group_indices.get(&key) {
            transition_groups[idx].1.push(raw);
        } else {
            let expanded = if raw_trans.is_empty() {
                vec![effective_key]
            } else {
                dfd::expand_runway_transition(raw_trans, airport_runways)
            };
            let idx = transition_groups.len();
            group_indices.insert(key, idx);
            transition_groups.push((expanded, vec![raw]));
        }
    }

    for (transitions, group_legs) in transition_groups {
        for transition in transitions {
            if proc_code != "3" && transition.starts_with("RW") {
                let stripped = dfd::strip_runway_prefix(&transition).to_string();
                if !distinct_rwys.iter().any(|existing| existing == &stripped) {
                    distinct_rwys.push(stripped);
                }
            }

            for raw in &group_legs {
                let wpt_ident = if dfd::is_waypoint_ref_table(raw.wpt_ref_table.as_deref()) {
                    raw.wpt_ident.clone()
                } else {
                    None
                };
                let nav_ident = if dfd::is_recommended_navaid_table(raw.nav_ref_table.as_deref()) {
                    raw.nav_ident.clone()
                } else {
                    None
                };
                let distance = opt_string_from_f64(dfd::convert_leg_distance(
                    raw.distance_time,
                    raw.route_dist_hold_time.as_deref(),
                ));
                let alt = dfd::format_leg_altitude(
                    raw.wpt_desc_code.as_deref(),
                    raw.alt_desc.as_deref(),
                    raw.alt1,
                    raw.alt2,
                );
                let vnav = dfd::convert_vertical_angle(raw.vertical_angle);
                let is_fly_over = i64::from(dfd::is_fly_over(raw.wpt_desc_code.as_deref()));
                let speed_limit = raw.speed_limit.map(|value| value.to_string());
                let speed_limit_description =
                    dfd::map_speed_limit_description(raw.speed_limit_desc.as_deref())
                        .map(str::to_string);
                let (center_lat, center_lon) = if dfd::is_center_waypoint_leg(
                    &raw.path_termination,
                    raw.center_ref_table.as_deref(),
                ) {
                    (raw.center_lat, raw.center_lon)
                } else {
                    (None, None)
                };

                normalized_legs.push(NormalizedDfdLeg {
                    type_code: raw.route_type.clone(),
                    transition: transition.clone(),
                    track_code: Some(raw.path_termination.clone()),
                    wpt_ident,
                    wpt_lat: raw.wpt_lat,
                    wpt_lon: raw.wpt_lon,
                    turn_dir: raw.turn_dir.clone(),
                    nav_ident,
                    nav_bear: opt_string_from_f64(raw.theta),
                    nav_dist: opt_string_from_f64(raw.rho),
                    course: opt_string_from_f64(raw.course),
                    distance,
                    alt,
                    vnav,
                    is_fly_over,
                    speed_limit,
                    speed_limit_description,
                    center_lat,
                    center_lon,
                });
            }
        }
    }

    let rwy = if proc_code == "3" {
        dfd::extract_iap_runway(proc_name, fallback_pg_ident)
    } else if distinct_rwys.len() == 1 {
        distinct_rwys.into_iter().next()
    } else {
        None
    };

    LoadedDfdProcedure {
        proc_code: proc_code.to_string(),
        icao: icao.into(),
        name: proc_name.into(),
        rwy: rwy.map(Into::into),
        legs: normalized_legs,
    }
}

fn apply_map_logic(
    merged_rows: &mut [MergedLeg],
    waypoints: &HashMap<i64, Waypoint>,
    runways_by_airport_and_ident: &HashMap<(i64, String), Runway>,
) {
    let geodesic = Geodesic::wgs84();
    let waypoint_by_coordinates = build_waypoint_coordinate_lookup(waypoints);
    for index in 0..merged_rows.len() {
        if merged_rows[index].altitude.as_deref() != Some("MAP") {
            continue;
        }

        let previous_context = merged_rows[..index].iter().rev().find_map(|row| {
            let altitude = row.altitude.as_deref()?;
            if altitude.is_empty() {
                return None;
            }
            Some((
                parse_altitude_value(altitude),
                row.latitude.zip(row.longitude),
            ))
        });
        let row = &mut merged_rows[index];
        row.map = Some(1);

        let runway_ident = row
            .rwy
            .as_deref()
            .map(|value| normalize_runway_value(Some(value)));
        let runway = runway_ident
            .as_ref()
            .map(|ident| (row.airport_id, ident.clone()))
            .as_ref()
            .and_then(|key| runways_by_airport_and_ident.get(key));

        if let (Some(latitude), Some(longitude)) = (row.latitude, row.longitude) {
            if let Some(name_lookup) =
                waypoint_by_coordinates.get(&(latitude.to_bits(), longitude.to_bits()))
            {
                match name_lookup {
                    CoordinateNameLookup::Single(name) => row.name = Some((*name).to_string()),
                    CoordinateNameLookup::Multiple if row.name.is_none() => {
                        if let Some(runway) = runway {
                            row.latitude = Some(runway.latitude);
                            row.longitude = Some(runway.longitude);
                            row.name = Some(build_runway_ident(&row.terminal));
                        }
                    }
                    CoordinateNameLookup::Multiple => {}
                }
            } else if let Some(runway) = runway {
                row.latitude = Some(runway.latitude);
                row.longitude = Some(runway.longitude);
                row.name = Some(build_runway_ident(&row.terminal));
            }
        } else if let Some(runway) = runway {
            row.latitude = Some(runway.latitude);
            row.longitude = Some(runway.longitude);
            row.name = Some(build_runway_ident(&row.terminal));
        }

        let runway_elevation = runway.and_then(|value| value.elevation);
        let slope_value = row.slope;
        let Some((Some(previous_altitude), Some((previous_lat, previous_lon)))) = previous_context
        else {
            continue;
        };
        let (Some(current_lat), Some(current_lon)) = (row.latitude, row.longitude) else {
            continue;
        };
        let (Some(runway_elevation), Some(slope_value)) = (runway_elevation, slope_value) else {
            continue;
        };

        let distance_m: f64 =
            geodesic.inverse(previous_lat, previous_lon, current_lat, current_lon);
        let distance_ft = distance_m / 0.3048;
        let altitude = previous_altitude - distance_ft * slope_value.to_radians().tan();
        let fallback = runway_elevation.round() + 50.0;
        let chosen_altitude = if runway_elevation + 50.0 <= altitude && altitude < 16_000.0 {
            altitude.round()
        } else {
            fallback
        };
        row.altitude = Some(chosen_altitude.round().to_string());
    }

    for row in &mut *merged_rows {
        if let Some(name) = row.name.as_deref() {
            row.name = Some(match name {
                "ZJ400" => "RW15".to_string(),
                "HJ600" => "RW06".to_string(),
                "QT800" => "RW27".to_string(),
                "RQ610" => "RW04".to_string(),
                "SC600" | "TK800" => "RW33".to_string(),
                _ => name.to_string(),
            });
        }
    }
}

fn build_waypoint_coordinate_lookup(
    waypoints: &HashMap<i64, Waypoint>,
) -> HashMap<(u64, u64), CoordinateNameLookup<'_>> {
    let mut grouped = HashMap::new();
    for waypoint in waypoints.values() {
        let key = (waypoint.latitude.to_bits(), waypoint.longitude.to_bits());
        match grouped.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(CoordinateNameLookup::Single(waypoint.ident.as_str()));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => match entry.get() {
                CoordinateNameLookup::Single(existing) if *existing == waypoint.ident.as_str() => {}
                CoordinateNameLookup::Single(_) => {
                    entry.insert(CoordinateNameLookup::Multiple);
                }
                CoordinateNameLookup::Multiple => {}
            },
        }
    }
    grouped
}

fn parse_altitude_value(value: &str) -> Option<f64> {
    let mut parsed = 0f64;
    let mut has_digit = false;
    for digit in value.bytes().filter(u8::is_ascii_digit) {
        parsed = parsed.mul_add(10.0, f64::from(digit - b'0'));
        has_digit = true;
    }
    has_digit.then_some(parsed)
}

fn apply_terminal_post_processing(merged_rows: &mut Vec<MergedLeg>) {
    let runway_transitions = build_transition_runway_lookup(merged_rows);

    for row in merged_rows.iter_mut() {
        if row.rwy.is_none() && row.transition.starts_with("RW") {
            row.rwy = Some(row.transition[2..].to_string().into());
            row.type_code = "5".to_string();
        }
    }

    let rows_to_process: Vec<(usize, MergedLeg)> = merged_rows
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, row)| row.transition == "ALL" && row.rwy.is_none())
        .collect();

    let mut expanded_rows: Vec<MergedLeg> = merged_rows
        .iter()
        .filter(|row| !(row.transition == "ALL" && row.rwy.is_none()))
        .cloned()
        .collect();

    for (_, row) in rows_to_process {
        let Some(runways) = runway_transitions
            .get(row.icao.as_ref())
            .and_then(|terminals| terminals.get(row.terminal.as_ref()))
        else {
            continue;
        };
        for rwy in runways {
            let mut cloned = row.clone();
            cloned.rwy = Some(rwy.clone().into());
            cloned.type_code = "5".to_string();
            expanded_rows.push(cloned);
        }
    }

    for row in &mut expanded_rows {
        if row.leg.as_deref() == Some("IF") && row.name.is_none() {
            if let Some(rwy) = row.rwy.as_ref() {
                row.name = Some(format!("RW{}", normalize_runway_value(Some(rwy.as_ref()))));
            }
        }
    }

    expanded_rows.sort_by(|left, right| {
        left.icao
            .as_ref()
            .cmp(right.icao.as_ref())
            .then(left.terminal.as_ref().cmp(right.terminal.as_ref()))
            .then(left.rwy.cmp(&right.rwy))
    });
    *merged_rows = expanded_rows;
}

fn build_transition_runway_lookup(
    merged_rows: &[MergedLeg],
) -> HashMap<String, HashMap<String, Vec<String>>> {
    let mut grouped = HashMap::new();
    for row in merged_rows {
        if !row.transition.starts_with("RW") {
            continue;
        }
        push_unique_nested_value(
            &mut grouped,
            row.icao.as_ref(),
            row.terminal.as_ref(),
            row.transition[2..].to_string(),
        );
    }
    grouped
}

fn build_terminal_runway_lookup(
    merged_rows: &[MergedLeg],
) -> HashMap<String, HashMap<String, Vec<String>>> {
    let mut grouped = HashMap::new();
    for row in merged_rows {
        let Some(rwy) = row.rwy.as_ref() else {
            continue;
        };
        push_unique_nested_value(
            &mut grouped,
            row.icao.as_ref(),
            row.terminal.as_ref(),
            rwy.to_string(),
        );
    }
    grouped
}

fn push_unique_nested_value(
    grouped: &mut HashMap<String, HashMap<String, Vec<String>>>,
    left: &str,
    right: &str,
    value: String,
) {
    let values = grouped
        .entry(left.to_string())
        .or_default()
        .entry(right.to_string())
        .or_default();
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}

fn write_terminal_lists(
    list_rows: &[ListRow],
    merged_rows_by_file: &HashMap<TerminalFileKey, IndexedTerminalFileRows<'_>>,
    permanent_path: &Path,
    navdata_path: &Path,
) -> Result<TerminalWriteResult> {
    let mut grouped: HashMap<(String, String), Vec<ListRow>> = HashMap::new();
    for row in list_rows.iter().cloned() {
        grouped
            .entry((row.icao.clone(), row.proc_code.clone()))
            .or_default()
            .push(row);
    }

    let mut files = Vec::new();
    for ((icao, proc_code), rows) in grouped {
        match write_list_file(
            &icao,
            &proc_code,
            &rows,
            merged_rows_by_file,
            permanent_path,
            navdata_path,
        )? {
            PendingTerminalBuild::Skip => {}
            PendingTerminalBuild::Pending(file_state) => files.push(file_state),
        }
    }

    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(TerminalWriteResult { files })
}

fn build_terminal_list_rows(
    procedures: &[LoadedDfdProcedure],
    merged_rows: &[MergedLeg],
) -> Vec<ListRow> {
    let runway_lookup = build_terminal_runway_lookup(merged_rows);
    let mut rows = Vec::new();
    for row in merged_rows {
        if let Some(proc_code) = transition_file_code(row) {
            rows.push(ListRow {
                proc_code: proc_code.to_string(),
                icao: row.icao.to_string(),
                name: row.transition.clone(),
                rwy: Some(row.terminal.to_string()),
            });
        }
    }

    let terminal_rows = procedures
        .iter()
        .filter(|procedure| !procedure.icao.chars().any(|c| c.is_ascii_digit()))
        .map(|procedure| ListRow {
            proc_code: procedure.proc_code.clone(),
            icao: procedure.icao.to_string(),
            name: procedure.name.to_string(),
            rwy: procedure.rwy.as_deref().map(str::to_string),
        });
    rows.extend(terminal_rows);

    let mut processed = Vec::new();
    for row in rows {
        if row.rwy.is_some() {
            processed.push(row);
            continue;
        }
        let Some(rwys) = runway_lookup
            .get(row.icao.as_str())
            .and_then(|names| names.get(row.name.as_str()))
        else {
            processed.push(row);
            continue;
        };
        if rwys.is_empty() {
            processed.push(row);
            continue;
        }
        let ListRow {
            proc_code,
            icao,
            name,
            rwy: _,
        } = row;
        for rwy in rwys {
            processed.push(ListRow {
                proc_code: proc_code.clone(),
                icao: icao.clone(),
                name: name.clone(),
                rwy: Some(rwy.clone()),
            });
        }
    }

    processed
}

fn write_list_file(
    icao: &str,
    proc_code: &str,
    rows: &[ListRow],
    merged_rows_by_file: &HashMap<TerminalFileKey, IndexedTerminalFileRows<'_>>,
    permanent_path: &Path,
    navdata_path: &Path,
) -> Result<PendingTerminalBuild> {
    let Some(file_name) = terminal_output_path(icao, proc_code, navdata_path) else {
        return Ok(PendingTerminalBuild::Skip);
    };
    let supplemental_root = navdata_path.join("Supplemental");
    let output_exists = file_name.exists();
    let seed_file =
        load_seed_terminal_file_contents(permanent_path, &supplemental_root, &file_name)?;
    let file_key = TerminalFileKey {
        icao: icao.to_string(),
        proc_code: proc_code.to_string(),
    };
    let mut parsed_seed = parse_terminal_file_contents(&file_name, &seed_file.contents);
    let mut missing_list_count = 0usize;
    for row in rows {
        let runway = zfill_runway_value(row.rwy.as_deref());
        if parsed_seed
            .existing
            .map
            .contains_key(&(row.name.clone(), runway.clone()))
        {
            continue;
        }
        missing_list_count += 1;
        let seq = parsed_seed.existing.next_seq;
        parsed_seed.existing.next_seq += 1;
        parsed_seed.existing.entries.push(ProcedureListEntry {
            name: row.name.clone(),
            rwy: runway.clone(),
            seq,
        });
        parsed_seed
            .existing
            .map
            .insert((row.name.clone(), runway.clone()), seq);
        insert_procedure_lookup(&mut parsed_seed.existing.procedures, &row.name, &runway);
    }

    let missing_detail_sections = collect_missing_detail_sections(
        &parsed_seed.existing.procedures,
        &parsed_seed.details,
        merged_rows_by_file.get(&file_key),
    );

    let base_contents = if missing_list_count > 0 {
        build_list_file_contents(&seed_file.contents, &parsed_seed.existing.entries)
    } else {
        seed_file.contents
    };

    let copy_source = if missing_list_count == 0 {
        seed_file.copy_source
    } else {
        None
    };

    if output_exists && missing_list_count == 0 && missing_detail_sections.is_empty() {
        return Ok(PendingTerminalBuild::Skip);
    }

    Ok(PendingTerminalBuild::Pending(PendingTerminalFile {
        file_key,
        path: file_name,
        base_contents,
        copy_source,
        missing_detail_sections,
        must_write: missing_list_count > 0 || !output_exists,
    }))
}

fn terminal_output_path(icao: &str, proc_code: &str, navdata_path: &Path) -> Option<PathBuf> {
    match proc_code {
        "2" => Some(
            navdata_path
                .join("Supplemental")
                .join("Sid")
                .join(format!("{icao}.sid")),
        ),
        "1" => Some(
            navdata_path
                .join("Supplemental")
                .join("Star")
                .join(format!("{icao}.star")),
        ),
        "3" => Some(
            navdata_path
                .join("Supplemental")
                .join("Star")
                .join(format!("{icao}.app")),
        ),
        "6" => Some(
            navdata_path
                .join("Supplemental")
                .join("Sid")
                .join(format!("{icao}.sidtrs")),
        ),
        "4" => Some(
            navdata_path
                .join("Supplemental")
                .join("Star")
                .join(format!("{icao}.startrs")),
        ),
        "A" => Some(
            navdata_path
                .join("Supplemental")
                .join("Star")
                .join(format!("{icao}.apptrs")),
        ),
        _ => None,
    }
}

fn load_seed_terminal_file_contents(
    permanent_path: &Path,
    supplemental_root: &Path,
    file_path: &Path,
) -> Result<SeedTerminalFileContents> {
    if file_path.exists() {
        return Ok(SeedTerminalFileContents {
            contents: fs::read_to_string(file_path)
                .with_context(|| format!("无法读取 {}", file_path.display()))?,
            copy_source: None,
        });
    }

    let relative = file_path
        .strip_prefix(supplemental_root)
        .with_context(|| format!("无法计算相对路径: {}", file_path.display()))?;
    let source_path = resolve_seed_source_path(permanent_path, relative);
    if !source_path.exists() {
        return Ok(SeedTerminalFileContents {
            contents: String::new(),
            copy_source: None,
        });
    }

    Ok(SeedTerminalFileContents {
        contents: fs::read_to_string(&source_path)
            .with_context(|| format!("无法读取 {}", source_path.display()))?,
        copy_source: Some(source_path),
    })
}

fn resolve_seed_source_path(permanent_path: &Path, relative: &Path) -> PathBuf {
    let direct_path = permanent_path.join(relative);
    if direct_path.exists() {
        return direct_path;
    }

    let mut normalized = PathBuf::new();
    for (index, component) in relative.components().enumerate() {
        let part = component.as_os_str().to_string_lossy();
        let adjusted = if index == 0 {
            match part.as_ref() {
                "Sid" => "SID",
                "Star" => "STAR",
                "Supp" => "SUPP",
                _ => part.as_ref(),
            }
        } else {
            part.as_ref()
        };
        normalized.push(adjusted);
    }

    permanent_path.join(normalized)
}

struct ParsedTerminalFile {
    existing: ExistingProcedureList,
    details: HashMap<String, HashSet<String>>,
}

struct SeedTerminalFileContents {
    contents: String,
    copy_source: Option<PathBuf>,
}

fn write_terminal_file(
    file_state: PendingTerminalFile,
    merged_rows_by_file: &HashMap<TerminalFileKey, IndexedTerminalFileRows<'_>>,
) -> Result<()> {
    let generated_sections = generate_missing_leg_sections(
        &file_state.file_key,
        &file_state.missing_detail_sections,
        merged_rows_by_file,
    );

    if generated_sections.is_empty() && !file_state.must_write {
        return Ok(());
    }

    if generated_sections.is_empty() {
        if let Some(copy_source) = file_state.copy_source.as_ref() {
            if let Some(parent) = file_state.path.parent() {
                fs::create_dir_all(parent)?;
            }
            let source_contents = fs::read_to_string(copy_source)
                .with_context(|| format!("无法读取 {}", copy_source.display()))?;
            crate::shared::io::write_text_file(&file_state.path, &source_contents)?;
            return Ok(());
        }
    }

    let mut output = file_state.base_contents;
    if !generated_sections.is_empty() {
        let trailing_newlines = output
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'\n')
            .count();
        if !output.is_empty() && trailing_newlines < 2 {
            for _ in trailing_newlines..2 {
                output.push('\n');
            }
        }
        output.push_str(&generated_sections);
    }
    if !output.ends_with('\n') {
        output.push('\n');
    }
    if let Some(parent) = file_state.path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::shared::io::write_text_file(&file_state.path, &output)?;
    Ok(())
}

fn parse_terminal_file_contents(file_path: &Path, contents: &str) -> ParsedTerminalFile {
    let extension = file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let should_parse_details = matches!(extension, "app" | "apptrs" | "sid" | "sidtrs" | "star");

    let mut existing = ExistingProcedureList::default();
    let mut details = HashMap::new();
    let mut max_seq = 0usize;
    let mut in_list_section = false;

    for line in contents.lines() {
        if line.starts_with("[list]") {
            in_list_section = true;
            continue;
        }
        if line.starts_with('[') {
            in_list_section = false;
        }
        if in_list_section {
            if let Some((seq, name, rwy)) = parse_procedure_line(line) {
                existing.entries.push(ProcedureListEntry {
                    name: name.to_string(),
                    rwy: rwy.to_string(),
                    seq,
                });
                existing
                    .map
                    .insert((name.to_string(), rwy.to_string()), seq);
                insert_procedure_lookup(&mut existing.procedures, name, rwy);
                max_seq = max_seq.max(seq);
            }
            continue;
        }
        if should_parse_details {
            if let Some((name, rwy)) = parse_detail_line(line) {
                insert_lookup_value(&mut details, name, rwy);
            }
        }
    }

    existing.next_seq = max_seq + 1;

    ParsedTerminalFile { existing, details }
}

fn build_list_file_contents(existing_contents: &str, entries: &[ProcedureListEntry]) -> String {
    let detail_start = existing_contents
        .lines()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| line.starts_with('[').then_some(index))
        .and_then(|index| nth_line_byte_index(existing_contents, index));

    let suffix = detail_start
        .map(|start| &existing_contents[start..])
        .unwrap_or_default();
    let mut output =
        String::with_capacity(existing_contents.len() + entries.len().saturating_mul(24));
    output.push_str("[list]\n");
    for entry in entries {
        let _ = writeln!(
            &mut output,
            "Procedure.{}={}.{}",
            entry.seq, entry.name, entry.rwy
        );
    }
    output.push_str(suffix.trim_start_matches('\n'));
    output
}

fn nth_line_byte_index(contents: &str, target_index: usize) -> Option<usize> {
    if target_index == 0 {
        return Some(0);
    }
    let mut line_index = 0usize;
    for (byte_index, ch) in contents.char_indices() {
        if ch == '\n' {
            line_index += 1;
            if line_index == target_index {
                return Some(byte_index + ch.len_utf8());
            }
        }
    }
    None
}

fn build_speed_limit(ex: Option<&TerminalLegExRow>) -> Option<String> {
    let value = ex?;
    match (
        value.speed_limit.as_deref(),
        value.speed_limit_description.as_deref(),
    ) {
        (Some(limit), Some(description)) => {
            let mut merged = String::with_capacity(limit.len() + description.len());
            merged.push_str(limit);
            merged.push_str(description);
            Some(merged)
        }
        (Some(limit), None) => Some(limit.to_string()),
        (None, Some(description)) => Some(description.to_string()),
        (None, None) => None,
    }
}

fn build_cross_this_point(ex: Option<&TerminalLegExRow>) -> Option<String> {
    match ex.and_then(|value| value.is_fly_over) {
        Some(0) => None,
        Some(value) => Some(
            value
                .to_f64()
                .map_or_else(|| value.to_string(), |raw| format!("{raw:.1}")),
        ),
        None => Some("nan".to_string()),
    }
}

fn parse_procedure_line(line: &str) -> Option<(usize, &str, &str)> {
    let payload = line.strip_prefix("Procedure.")?;
    let (seq, name_rwy) = payload.split_once('=')?;
    let (name, rwy) = name_rwy.rsplit_once('.')?;
    if name.is_empty()
        || rwy.is_empty()
        || name.contains(char::is_whitespace)
        || rwy.contains(char::is_whitespace)
    {
        return None;
    }
    Some((seq.parse().ok()?, name, rwy))
}

fn parse_detail_line(line: &str) -> Option<(&str, &str)> {
    let payload = line.strip_prefix('[')?.strip_suffix(']')?;
    let mut parts = payload.split('.');
    let name = parts.next()?;
    let rwy = parts.next()?;
    parts.next()?;
    if name.is_empty()
        || rwy.is_empty()
        || name.contains(char::is_whitespace)
        || rwy.contains(char::is_whitespace)
    {
        return None;
    }
    Some((name, rwy))
}

fn merged_leg_file_key(row: &MergedLeg) -> TerminalFileKey {
    let proc_code = transition_file_code(row).map_or_else(|| row.proc_code.clone(), str::to_string);
    TerminalFileKey {
        icao: row.icao.to_string(),
        proc_code,
    }
}

fn merged_leg_section_key(row: &MergedLeg) -> TerminalSectionKey {
    if transition_file_code(row).is_some() {
        TerminalSectionKey {
            transition: row.transition.clone(),
            via: row.terminal.to_string(),
        }
    } else {
        TerminalSectionKey {
            transition: row.terminal.to_string(),
            via: zfill_runway_value(row.rwy.as_deref()),
        }
    }
}

/// Maps Fenix transition leg types to iFly's dedicated transition files.
fn transition_file_code(row: &MergedLeg) -> Option<&'static str> {
    transition_file_code_values(&row.proc_code, &row.type_code)
}

fn transition_file_code_values(proc_code: &str, type_code: &str) -> Option<&'static str> {
    match (proc_code, type_code) {
        ("1", "1" | "4") => Some("4"),
        ("2", "3" | "6") => Some("6"),
        ("3", "A") => Some("A"),
        _ => None,
    }
}

fn generate_missing_leg_sections(
    file_key: &TerminalFileKey,
    missing_detail_sections: &[usize],
    merged_rows_by_file: &HashMap<TerminalFileKey, IndexedTerminalFileRows<'_>>,
) -> String {
    let Some(indexed_rows) = merged_rows_by_file.get(file_key) else {
        return String::new();
    };
    let missing_section_set: HashSet<usize> = missing_detail_sections.iter().copied().collect();
    let mut output = String::new();
    let mut current_transition = String::new();
    let mut current_via = String::new();
    let mut seq = 0usize;
    let mut wrote_section = false;

    for (section_index, row) in &indexed_rows.ordered_rows {
        if !missing_section_set.contains(section_index) {
            continue;
        }
        let section_key = &indexed_rows.section_keys[*section_index];
        if current_transition != section_key.transition || current_via != section_key.via {
            current_transition.clear();
            current_transition.push_str(&section_key.transition);
            current_via.clear();
            current_via.push_str(&section_key.via);
            seq = 0;
        } else {
            seq += 1;
        }

        if wrote_section {
            output.push('\n');
        }
        wrote_section = true;

        let _ = writeln!(
            &mut output,
            "[{}.{}.{}]",
            section_key.transition, section_key.via, seq
        );
        append_leg_field(&mut output, "Leg", row.leg.as_deref());
        append_leg_field(&mut output, "TurnDirection", row.turn_direction.as_deref());
        append_leg_field(&mut output, "Name", row.name.as_deref());

        let latitude = opt_string_from_f64(row.latitude);
        append_leg_field(&mut output, "Latitude", latitude.as_deref());
        let longitude = opt_string_from_f64(row.longitude);
        append_leg_field(&mut output, "Longitude", longitude.as_deref());

        append_leg_field(&mut output, "Frequency", row.frequency.as_deref());
        append_leg_field(&mut output, "NavBear", row.nav_bear.as_deref());
        append_leg_field(&mut output, "NavDist", row.nav_dist.as_deref());
        append_leg_field(&mut output, "Heading", row.heading.as_deref());
        append_leg_field(&mut output, "Dist", row.dist.as_deref());
        append_leg_field(
            &mut output,
            "CrossThisPoint",
            row.cross_this_point.as_deref(),
        );
        append_leg_field(&mut output, "Altitude", row.altitude.as_deref());

        let map = row.map.map(|value| value.to_string());
        append_leg_field(&mut output, "MAP", map.as_deref());
        let slope = row.slope.map(trimmed_float);
        append_leg_field(&mut output, "Slope", slope.as_deref());
        append_leg_field(&mut output, "Speed", row.speed.as_deref());

        let center_lat = opt_string_from_f64(row.center_lat);
        append_leg_field(&mut output, "CenterLat", center_lat.as_deref());
        let center_lon = opt_string_from_f64(row.center_lon);
        append_leg_field(&mut output, "CenterLon", center_lon.as_deref());

        if output.ends_with('\n') {
            output.pop();
        }
    }

    output
}

fn collect_missing_detail_sections(
    procedures: &HashMap<String, HashSet<String>>,
    details: &HashMap<String, HashSet<String>>,
    indexed_rows: Option<&IndexedTerminalFileRows<'_>>,
) -> Vec<usize> {
    let Some(indexed_rows) = indexed_rows else {
        return Vec::new();
    };
    let mut missing_sections = Vec::new();
    for (section_index, section_key) in indexed_rows.section_keys.iter().enumerate() {
        if !lookup_contains(procedures, &section_key.transition, &section_key.via) {
            continue;
        }
        if lookup_contains(details, &section_key.transition, &section_key.via) {
            continue;
        }
        missing_sections.push(section_index);
    }
    missing_sections
}

fn insert_lookup_value(grouped: &mut HashMap<String, HashSet<String>>, left: &str, right: &str) {
    grouped
        .entry(left.to_string())
        .or_default()
        .insert(right.to_string());
}

fn insert_procedure_lookup(grouped: &mut HashMap<String, HashSet<String>>, name: &str, rwy: &str) {
    if name.is_empty() || rwy.is_empty() {
        return;
    }
    insert_lookup_value(grouped, name, rwy);
}

fn lookup_contains(grouped: &HashMap<String, HashSet<String>>, left: &str, right: &str) -> bool {
    grouped
        .get(left)
        .is_some_and(|values| values.contains(right))
}

fn append_leg_field(section: &mut String, key: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        let _ = writeln!(section, "{key}={value}");
    }
}

fn get_revision_code_from_config(conn: &Connection) -> Result<String> {
    read_fenix_airac_cycle(conn)
}

fn normalize_runway_value(raw_value: Option<&str>) -> String {
    let Some(raw_value) = raw_value else {
        return String::new();
    };
    let raw_value = raw_value.trim().to_uppercase();
    if raw_value.is_empty() {
        return raw_value;
    }
    if let Ok(value) = raw_value.parse::<f64>() {
        if let Some(rounded) = value.round().to_i64() {
            return format!("{rounded:02}");
        }
    }
    let digits: String = raw_value.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        raw_value
    } else {
        format!("{digits:0>2}")
    }
}

fn zfill_runway_value(raw_value: Option<&str>) -> String {
    let Some(raw_value) = raw_value else {
        return "None".to_string();
    };
    let raw_value = raw_value.trim().to_string();
    if raw_value.len() >= 2 {
        raw_value
    } else {
        format!("{raw_value:0>2}")
    }
}

fn build_runway_ident(terminal_value: &str) -> String {
    if terminal_value.len() >= 4 {
        let ident = terminal_value[1..4].replace('-', "");
        if !ident.is_empty() {
            return format!("RW{ident}");
        }
    }
    "RWXX".to_string()
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{get_revision_code_from_config, terminal_output_path, transition_file_code_values};

    #[test]
    fn maps_all_ifly_transition_families() {
        assert_eq!(transition_file_code_values("1", "1"), Some("4"));
        assert_eq!(transition_file_code_values("1", "4"), Some("4"));
        assert_eq!(transition_file_code_values("2", "3"), Some("6"));
        assert_eq!(transition_file_code_values("2", "6"), Some("6"));
        assert_eq!(transition_file_code_values("3", "A"), Some("A"));
        assert_eq!(transition_file_code_values("1", "2"), None);
    }

    #[test]
    fn maps_fenix_base_procedures_to_ifly_files() {
        let root = std::path::Path::new("navdata");
        assert_eq!(
            terminal_output_path("ZWTK", "2", root),
            Some(root.join("Supplemental/Sid/ZWTK.sid"))
        );
        assert_eq!(
            terminal_output_path("ZUZH", "1", root),
            Some(root.join("Supplemental/Star/ZUZH.star"))
        );
        assert_eq!(
            terminal_output_path("ZBCF", "3", root),
            Some(root.join("Supplemental/Star/ZBCF.app"))
        );
    }

    #[test]
    fn accepts_fenix_cycle_name_with_revision_suffix() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tbl_hdr_header (cycle TEXT);
             INSERT INTO tbl_hdr_header (cycle) VALUES ('2608n1');",
        )
        .unwrap();

        assert_eq!(get_revision_code_from_config(&conn).unwrap(), "2608");
    }
}
