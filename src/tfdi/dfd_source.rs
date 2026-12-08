use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use serde_json::{Map, Number, Value};

use crate::shared::db::{
    open_fenix_connection, row_opt_f64, row_opt_i64, row_opt_string, row_string,
};
use crate::shared::dfd;
use crate::tfdi::airways::WaypointCandidate;
use crate::tfdi::db_json::json_to_i64;
use crate::tfdi::terminal_filters::is_excluded_terminal_row;
use crate::tfdi::terminal_legs::TerminalLegRecord;

#[derive(Clone, Debug)]
struct RefCandidate {
    id: i64,
    icao_code: String,
    airport_or_region: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Clone, Debug)]
struct RunwayMeta {
    runway_id: i64,
    crossing_height: i64,
    elevation: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogTerminalLeg {
    pub(crate) leg_type: String,
    pub(crate) transition: String,
    pub(crate) track_code: Option<String>,
    pub(crate) wpt_id: Option<i64>,
    pub(crate) wpt_lat: Option<f64>,
    pub(crate) wpt_lon: Option<f64>,
    pub(crate) turn_dir: Option<String>,
    pub(crate) nav_id: Option<i64>,
    pub(crate) nav_lat: Option<f64>,
    pub(crate) nav_lon: Option<f64>,
    pub(crate) nav_bear: Option<f64>,
    pub(crate) nav_dist: Option<f64>,
    pub(crate) course: Option<f64>,
    pub(crate) distance: Option<f64>,
    pub(crate) alt: Option<String>,
    pub(crate) vnav: Option<f64>,
    pub(crate) center_id: Option<i64>,
    pub(crate) center_lat: Option<f64>,
    pub(crate) center_lon: Option<f64>,
    pub(crate) is_fly_over: i64,
    pub(crate) speed_limit: Option<i64>,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogProcedure {
    pub(crate) airport_id: i64,
    pub(crate) proc_code: i64,
    pub(crate) icao: String,
    pub(crate) full_name: String,
    pub(crate) name: String,
    pub(crate) rwy: Option<String>,
    pub(crate) rwy_id: Option<i64>,
    pub(crate) legs: Vec<CatalogTerminalLeg>,
}

pub(crate) struct ResolvedTerminals {
    pub(crate) terminal_rows: Vec<Map<String, Value>>,
    pub(crate) terminal_legs: Vec<TerminalLegRecord>,
    pub(crate) runway_ids_by_terminal: FxHashMap<i64, i64>,
    pub(crate) allowed_terminal_ids: FxHashSet<i64>,
    pub(crate) has_excluded_existing_terminals: bool,
}

pub(crate) struct DfdCatalog {
    airports: Vec<Map<String, Value>>,
    airport_lookup: Vec<Map<String, Value>>,
    runways: Vec<Map<String, Value>>,
    ilses: Vec<Map<String, Value>>,
    navaids: Vec<Map<String, Value>>,
    navaid_lookup: Vec<Map<String, Value>>,
    waypoints: Vec<Map<String, Value>>,
    waypoint_lookup: Vec<Map<String, Value>>,
    runway_coords: FxHashMap<i64, (f64, f64)>,
    waypoint_coords: FxHashMap<i64, (f64, f64)>,
    navaid_coords: FxHashMap<i64, (f64, f64)>,
    waypoint_candidates: FxHashMap<String, Vec<WaypointCandidate>>,
    procedures: Vec<CatalogProcedure>,
}

struct LoadedNavaids {
    navaids: Vec<Map<String, Value>>,
    navaid_lookup: Vec<Map<String, Value>>,
    navaid_coords: FxHashMap<i64, (f64, f64)>,
    navaid_ref_index: FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    ils_dme_keys: FxHashSet<(String, String)>,
    collocated_records: Vec<CollocatedNavaidRecord>,
}

struct CollocatedNavaidRecord {
    tag: &'static str,
    ident: String,
    name: String,
    latitude: f64,
    longitude: f64,
    navaid_id: i64,
    icao_code: String,
    airport_ident: String,
}

struct LoadedWaypoints {
    waypoints: Vec<Map<String, Value>>,
    waypoint_lookup: Vec<Map<String, Value>>,
    waypoint_coords: FxHashMap<i64, (f64, f64)>,
    waypoint_ref_index: FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    waypoint_candidates: FxHashMap<String, Vec<WaypointCandidate>>,
}

struct LoadedAirports {
    airports: Vec<Map<String, Value>>,
    airport_lookup: Vec<Map<String, Value>>,
    airport_id_by_icao: FxHashMap<String, i64>,
    airport_icao_code_by_icao: FxHashMap<String, String>,
}

struct LoadedRunways {
    runways: Vec<Map<String, Value>>,
    runway_meta_by_key: FxHashMap<(String, String), RunwayMeta>,
    runway_coords: FxHashMap<i64, (f64, f64)>,
    runways_by_airport: FxHashMap<String, Vec<String>>,
}

struct RawDfdProcLeg {
    airport_ident: String,
    proc_ident: String,
    route_type: String,
    transition: Option<String>,
    path_termination: String,
    wpt_ident: Option<String>,
    wpt_icao_code: Option<String>,
    wpt_ref_table: Option<String>,
    wpt_lat: Option<f64>,
    wpt_lon: Option<f64>,
    turn_dir: Option<String>,
    nav_ident: Option<String>,
    nav_icao_code: Option<String>,
    nav_ref_table: Option<String>,
    nav_lat: Option<f64>,
    nav_lon: Option<f64>,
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
    center_ident: Option<String>,
    center_icao_code: Option<String>,
    center_ref_table: Option<String>,
    center_lat: Option<f64>,
    center_lon: Option<f64>,
}

struct GroupedProcedureInput<'a> {
    proc_code: i64,
    airport_ident: &'a str,
    proc_ident: &'a str,
    raw_legs: Vec<RawDfdProcLeg>,
    airport_id_by_icao: &'a FxHashMap<String, i64>,
    airport_icao_code_by_icao: &'a FxHashMap<String, String>,
    runway_meta_by_key: &'a FxHashMap<(String, String), RunwayMeta>,
    runways_by_airport: &'a FxHashMap<String, Vec<String>>,
    waypoint_ref_index: &'a FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    navaid_ref_index: &'a FxHashMap<(&'static str, String), Vec<RefCandidate>>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct TerminalMatchKey {
    icao: String,
    proc_code: i64,
    name: String,
    rwy: String,
}

fn fast_map<K, V>(capacity: usize) -> FxHashMap<K, V> {
    FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher)
}

fn json_float(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn json_opt_i64(value: Option<i64>) -> Value {
    value.map_or(Value::Null, |v| Value::Number(Number::from(v)))
}

fn json_opt_string(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

impl DfdCatalog {
    pub(crate) fn load(db_path: &Path) -> Result<Self> {
        let conn = open_fenix_connection(db_path)?;

        let loaded_airports = load_airports(&conn)?;
        let loaded_runways = load_runways(&conn, &loaded_airports.airport_id_by_icao)?;
        let loaded_navaids = load_navaids(&conn)?;
        let ilses = load_ilses(
            &conn,
            &loaded_runways.runway_meta_by_key,
            &loaded_navaids.ils_dme_keys,
        )?;
        let loaded_waypoints = load_waypoints(&conn, &loaded_navaids.collocated_records)?;
        let procedures = load_procedures(
            &conn,
            &loaded_airports.airport_id_by_icao,
            &loaded_airports.airport_icao_code_by_icao,
            &loaded_runways.runway_meta_by_key,
            &loaded_runways.runways_by_airport,
            &loaded_waypoints.waypoint_ref_index,
            &loaded_navaids.navaid_ref_index,
        )?;

        Ok(Self {
            airports: loaded_airports.airports,
            airport_lookup: loaded_airports.airport_lookup,
            runways: loaded_runways.runways,
            ilses,
            navaids: loaded_navaids.navaids,
            navaid_lookup: loaded_navaids.navaid_lookup,
            waypoints: loaded_waypoints.waypoints,
            waypoint_lookup: loaded_waypoints.waypoint_lookup,
            runway_coords: loaded_runways.runway_coords,
            waypoint_coords: loaded_waypoints.waypoint_coords,
            navaid_coords: loaded_navaids.navaid_coords,
            waypoint_candidates: loaded_waypoints.waypoint_candidates,
            procedures,
        })
    }

    pub(crate) fn table_rows(&self, table_name: &str) -> &[Map<String, Value>] {
        match table_name {
            "Airports" => &self.airports,
            "AirportLookup" => &self.airport_lookup,
            "Runways" => &self.runways,
            "Ilses" => &self.ilses,
            "Navaids" => &self.navaids,
            "NavaidLookup" => &self.navaid_lookup,
            "Waypoints" => &self.waypoints,
            "WaypointLookup" => &self.waypoint_lookup,
            _ => &[],
        }
    }

    pub(crate) fn waypoint_candidates_for_idents(
        &self,
        required_idents: &FxHashSet<String>,
    ) -> FxHashMap<String, Vec<WaypointCandidate>> {
        let mut out = fast_map(required_idents.len());
        for ident in required_idents {
            if let Some(candidates) = self.waypoint_candidates.get(ident) {
                out.insert(ident.clone(), candidates.clone());
            }
        }
        out
    }

    pub(crate) const fn runway_coords(&self) -> &FxHashMap<i64, (f64, f64)> {
        &self.runway_coords
    }

    pub(crate) const fn waypoint_coords(&self) -> &FxHashMap<i64, (f64, f64)> {
        &self.waypoint_coords
    }

    pub(crate) const fn navaid_coords(&self) -> &FxHashMap<i64, (f64, f64)> {
        &self.navaid_coords
    }

    pub(crate) fn resolve_terminals(
        &self,
        existing_rows: &[Map<String, Value>],
        start_terminal_id: i64,
    ) -> ResolvedTerminals {
        let mut used_ids: FxHashSet<i64> = FxHashSet::with_capacity_and_hasher(
            existing_rows.len() + self.procedures.len(),
            FxBuildHasher,
        );
        let mut allowed_terminal_ids = FxHashSet::with_capacity_and_hasher(
            existing_rows.len() + self.procedures.len(),
            FxBuildHasher,
        );
        let mut existing_id_by_key: FxHashMap<TerminalMatchKey, i64> =
            fast_map(existing_rows.len());

        let mut max_existing_id = 0i64;
        let mut has_excluded_existing_terminals = false;
        for row in existing_rows {
            let Some(id) = json_to_i64(row.get("ID")) else {
                continue;
            };
            used_ids.insert(id);
            max_existing_id = max_existing_id.max(id);
            if is_excluded_terminal_row(row) {
                has_excluded_existing_terminals = true;
                continue;
            }
            allowed_terminal_ids.insert(id);
            if let Some(key) = existing_terminal_match_key(row) {
                existing_id_by_key.entry(key).or_insert(id);
            }
        }

        let mut next_id = start_terminal_id
            .max(max_existing_id.saturating_add(1))
            .max(1);
        let mut terminal_rows = Vec::with_capacity(self.procedures.len());
        let mut assigned_procedures: Vec<(i64, &CatalogProcedure)> =
            Vec::with_capacity(self.procedures.len());

        for procedure in &self.procedures {
            let key = TerminalMatchKey {
                icao: procedure.icao.clone(),
                proc_code: procedure.proc_code,
                name: procedure.name.clone(),
                rwy: procedure.rwy.clone().unwrap_or_default(),
            };
            let terminal_id = if let Some(&existing_id) = existing_id_by_key.get(&key) {
                existing_id
            } else {
                while used_ids.contains(&next_id) {
                    next_id = next_id.saturating_add(1);
                }
                let allocated = next_id;
                used_ids.insert(allocated);
                existing_id_by_key.insert(key, allocated);
                next_id = next_id.saturating_add(1);
                allocated
            };

            allowed_terminal_ids.insert(terminal_id);
            terminal_rows.push(build_terminal_map(terminal_id, procedure));
            if terminal_id >= start_terminal_id {
                assigned_procedures.push((terminal_id, procedure));
            }
        }

        assigned_procedures.sort_by_key(|(terminal_id, _)| *terminal_id);

        let mut runway_ids_by_terminal = fast_map(assigned_procedures.len());
        let mut terminal_legs = Vec::new();
        let mut next_leg_id = 1i64;

        for (terminal_id, procedure) in assigned_procedures {
            if let Some(rwy_id) = procedure.rwy_id {
                runway_ids_by_terminal.insert(terminal_id, rwy_id);
            }
            for leg in &procedure.legs {
                terminal_legs.push(TerminalLegRecord::from_catalog(
                    next_leg_id,
                    terminal_id,
                    leg,
                ));
                next_leg_id += 1;
            }
        }

        ResolvedTerminals {
            terminal_rows,
            terminal_legs,
            runway_ids_by_terminal,
            allowed_terminal_ids,
            has_excluded_existing_terminals,
        }
    }
}

fn existing_terminal_match_key(row: &Map<String, Value>) -> Option<TerminalMatchKey> {
    let icao = row.get("ICAO").and_then(Value::as_str)?.trim().to_string();
    let proc_code = json_to_i64(row.get("Proc"))?;
    let name = row.get("Name").and_then(Value::as_str)?.trim().to_string();
    let rwy = match row.get("Rwy") {
        Some(Value::String(text)) => text.trim().to_string(),
        _ => String::new(),
    };
    Some(TerminalMatchKey {
        icao,
        proc_code,
        name,
        rwy,
    })
}

fn build_terminal_map(id: i64, procedure: &CatalogProcedure) -> Map<String, Value> {
    let mut map = Map::with_capacity(8);
    map.insert("ID".to_string(), Value::Number(Number::from(id)));
    map.insert(
        "AirportID".to_string(),
        Value::Number(Number::from(procedure.airport_id)),
    );
    map.insert(
        "Proc".to_string(),
        Value::Number(Number::from(procedure.proc_code)),
    );
    map.insert("ICAO".to_string(), Value::String(procedure.icao.clone()));
    map.insert(
        "FullName".to_string(),
        Value::String(procedure.full_name.clone()),
    );
    map.insert("Name".to_string(), Value::String(procedure.name.clone()));
    map.insert("Rwy".to_string(), json_opt_string(procedure.rwy.clone()));
    map.insert("RwyID".to_string(), json_opt_i64(procedure.rwy_id));
    map
}

fn load_airports(conn: &Connection) -> Result<LoadedAirports> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, airport_name, airport_ref_latitude, airport_ref_longitude, \
         elevation, transition_altitude, icao_code \
         FROM tbl_pa_airports",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row_string(row, 1)?,
            row_opt_f64(row, 2)?.unwrap_or_default(),
            row_opt_f64(row, 3)?.unwrap_or_default(),
            row_opt_i64(row, 4)?.unwrap_or_default(),
            row_opt_i64(row, 5)?.unwrap_or_default(),
            row_string(row, 6)?,
        ))
    })?;

    let mut airports = Vec::with_capacity(16_384);
    let mut airport_lookup = Vec::with_capacity(16_384);
    let mut airport_id_by_icao = fast_map(16_384);
    let mut airport_icao_code_by_icao = fast_map(16_384);

    for (id, row) in (1i64..).zip(rows) {
        let (icao, name, latitude, longitude, elevation, transition_altitude, icao_code) = row?;

        airport_id_by_icao.insert(icao.clone(), id);
        airport_icao_code_by_icao.insert(icao.clone(), icao_code.clone());

        let mut ap_map = Map::with_capacity(8);
        ap_map.insert("ID".to_string(), Value::Number(Number::from(id)));
        ap_map.insert("Name".to_string(), Value::String(name));
        ap_map.insert("ICAO".to_string(), Value::String(icao.clone()));
        ap_map.insert("PrimaryID".to_string(), Value::Null);
        ap_map.insert("Latitude".to_string(), json_float(latitude));
        ap_map.insert("Longitude".to_string(), json_float(longitude));
        ap_map.insert(
            "Elevation".to_string(),
            Value::Number(Number::from(elevation)),
        );
        ap_map.insert(
            "TransitionAltitude".to_string(),
            Value::Number(Number::from(transition_altitude)),
        );
        airports.push(ap_map);

        let mut lookup_map = Map::with_capacity(2);
        lookup_map.insert(
            "extID".to_string(),
            Value::String(format!("{icao_code}{icao}")),
        );
        lookup_map.insert("ID".to_string(), Value::Number(Number::from(id)));
        airport_lookup.push(lookup_map);
    }

    Ok(LoadedAirports {
        airports,
        airport_lookup,
        airport_id_by_icao,
        airport_icao_code_by_icao,
    })
}

fn load_runways(
    conn: &Connection,
    airport_id_by_icao: &FxHashMap<String, i64>,
) -> Result<LoadedRunways> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, runway_identifier, runway_true_bearing, runway_length, \
         runway_width, surface_code, runway_latitude, runway_longitude, \
         landing_threshold_elevation, threshold_crossing_height \
         FROM tbl_pg_runways",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row_string(row, 1)?,
            row_opt_f64(row, 2)?.unwrap_or_default(),
            row_opt_f64(row, 3)?.unwrap_or_default(),
            row_opt_i64(row, 4)?.unwrap_or_default(),
            row_opt_string(row, 5)?,
            row_opt_f64(row, 6)?.unwrap_or_default(),
            row_opt_f64(row, 7)?.unwrap_or_default(),
            row_opt_i64(row, 8)?.unwrap_or_default(),
            row_opt_i64(row, 9)?.unwrap_or_default(),
        ))
    })?;

    let mut runways = Vec::with_capacity(42_000);
    let mut runway_meta_by_key = fast_map(42_000);
    let mut runway_coords = fast_map(42_000);
    let mut runways_by_airport: FxHashMap<String, Vec<String>> = fast_map(16_384);
    let mut next_id = 1i64;

    for row in rows {
        let (
            airport_ident,
            raw_rwy_ident,
            true_heading,
            raw_length,
            width,
            surface_code,
            latitude,
            longitude,
            elevation,
            crossing_height,
        ) = row?;
        let Some(&airport_id) = airport_id_by_icao.get(&airport_ident) else {
            continue;
        };

        let id = next_id;
        next_id += 1;

        runways_by_airport
            .entry(airport_ident.clone())
            .or_default()
            .push(raw_rwy_ident.clone());
        let ident = dfd::strip_runway_prefix(&raw_rwy_ident).to_string();
        runway_meta_by_key.insert(
            (airport_ident, raw_rwy_ident),
            RunwayMeta {
                runway_id: id,
                crossing_height,
                elevation,
            },
        );
        runway_coords.insert(id, (latitude, longitude));

        let length = raw_length.round() as i64;
        let surface = dfd::map_runway_surface(surface_code.as_deref());

        let mut rwy_map = Map::with_capacity(10);
        rwy_map.insert("ID".to_string(), Value::Number(Number::from(id)));
        rwy_map.insert(
            "AirportID".to_string(),
            Value::Number(Number::from(airport_id)),
        );
        rwy_map.insert("Ident".to_string(), Value::String(ident));
        rwy_map.insert("TrueHeading".to_string(), json_float(true_heading));
        rwy_map.insert("Length".to_string(), Value::Number(Number::from(length)));
        rwy_map.insert("Width".to_string(), Value::Number(Number::from(width)));
        rwy_map.insert("Surface".to_string(), Value::String(surface.to_string()));
        rwy_map.insert("Latitude".to_string(), json_float(latitude));
        rwy_map.insert("Longitude".to_string(), json_float(longitude));
        rwy_map.insert(
            "Elevation".to_string(),
            Value::Number(Number::from(elevation)),
        );
        runways.push(rwy_map);
    }

    Ok(LoadedRunways {
        runways,
        runway_meta_by_key,
        runway_coords,
        runways_by_airport,
    })
}

fn load_navaids(conn: &Connection) -> Result<LoadedNavaids> {
    let mut navaids = Vec::with_capacity(12_500);
    let mut navaid_lookup = Vec::with_capacity(12_500);
    let mut navaid_coords = fast_map(12_500);
    let mut navaid_ref_index: FxHashMap<(&'static str, String), Vec<RefCandidate>> =
        fast_map(12_500);
    let mut ils_dme_keys: FxHashSet<(String, String)> =
        FxHashSet::with_capacity_and_hasher(4_096, FxBuildHasher);
    let mut collocated_records = Vec::with_capacity(12_500);
    let mut nav_key_counts: FxHashMap<(String, i64, String), i64> = fast_map(12_500);
    let mut next_id = 1i64;

    {
        let mut stmt = conn.prepare(
            "SELECT navaid_identifier, navaid_class, navaid_name, navaid_frequency, \
             COALESCE(navaid_latitude, dme_latitude), COALESCE(navaid_longitude, dme_longitude), \
             dme_elevation, station_declination, magnetic_variation, icao_code, airport_identifier \
             FROM tbl_d_vhfnavaids",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row_string(row, 1)?,
                row_string(row, 2)?,
                row_opt_f64(row, 3)?.unwrap_or_default(),
                row_opt_f64(row, 4)?,
                row_opt_f64(row, 5)?,
                row_opt_i64(row, 6)?.unwrap_or_default(),
                row_opt_f64(row, 7)?,
                row_opt_f64(row, 8)?,
                row_opt_string(row, 9)?.unwrap_or_default(),
                row_opt_string(row, 10)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (
                ident,
                class_code,
                name,
                raw_freq,
                Some(latitude),
                Some(longitude),
                elevation,
                declination,
                mag_var,
                icao_code,
                airport_ident,
            ) = row?
            else {
                continue;
            };
            if dfd::is_ils_dme_class(&class_code) && !airport_ident.is_empty() {
                ils_dme_keys.insert((airport_ident.clone(), ident.clone()));
            }
            let (type_code, usage) = dfd::parse_vhf_navaid_class(&class_code);
            let slaved_var = declination.or(mag_var).unwrap_or_default();
            let id = next_id;
            next_id += 1;

            push_navaid_entry(
                NavaidBuildParams {
                    id,
                    tag: "D ",
                    ident,
                    type_code,
                    name,
                    freq: dfd::freq_to_packed_bcd(raw_freq),
                    usage,
                    latitude,
                    longitude,
                    elevation,
                    slaved_var,
                    icao_code,
                    airport_ident,
                },
                &mut navaids,
                &mut navaid_lookup,
                &mut navaid_coords,
                &mut navaid_ref_index,
                &mut nav_key_counts,
                &mut collocated_records,
            );
        }
    }

    for (tag, table, select_sql) in [
        (
            "DB",
            "tbl_db_enroute_ndbnavaids",
            "SELECT navaid_identifier, navaid_class, navaid_name, navaid_frequency, \
             navaid_latitude, navaid_longitude, magnetic_variation, icao_code, '' \
             FROM tbl_db_enroute_ndbnavaids",
        ),
        (
            "PN",
            "tbl_pn_terminal_ndbnavaids",
            "SELECT navaid_identifier, navaid_class, navaid_name, navaid_frequency, \
             navaid_latitude, navaid_longitude, magnetic_variation, icao_code, airport_identifier \
             FROM tbl_pn_terminal_ndbnavaids",
        ),
    ] {
        let mut stmt = conn
            .prepare(select_sql)
            .with_context(|| format!("读取 {table} 失败"))?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row_string(row, 1)?,
                row_string(row, 2)?,
                row_opt_f64(row, 3)?.unwrap_or_default(),
                row_opt_f64(row, 4)?,
                row_opt_f64(row, 5)?,
                row_opt_f64(row, 6)?.unwrap_or_default(),
                row_opt_string(row, 7)?.unwrap_or_default(),
                row_opt_string(row, 8)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (
                ident,
                class_code,
                name,
                raw_freq,
                Some(latitude),
                Some(longitude),
                slaved_var,
                icao_code,
                airport_ident,
            ) = row?
            else {
                continue;
            };
            let usage = dfd::parse_ndb_navaid_class(&class_code);
            let id = next_id;
            next_id += 1;

            push_navaid_entry(
                NavaidBuildParams {
                    id,
                    tag,
                    ident,
                    type_code: 5,
                    name,
                    freq: dfd::freq_to_packed_bcd(raw_freq),
                    usage,
                    latitude,
                    longitude,
                    elevation: 0,
                    slaved_var,
                    icao_code,
                    airport_ident,
                },
                &mut navaids,
                &mut navaid_lookup,
                &mut navaid_coords,
                &mut navaid_ref_index,
                &mut nav_key_counts,
                &mut collocated_records,
            );
        }
    }

    Ok(LoadedNavaids {
        navaids,
        navaid_lookup,
        navaid_coords,
        navaid_ref_index,
        ils_dme_keys,
        collocated_records,
    })
}

struct NavaidBuildParams {
    id: i64,
    tag: &'static str,
    ident: String,
    type_code: i64,
    name: String,
    freq: i64,
    usage: &'static str,
    latitude: f64,
    longitude: f64,
    elevation: i64,
    slaved_var: f64,
    icao_code: String,
    airport_ident: String,
}

fn push_navaid_entry(
    params: NavaidBuildParams,
    navaids: &mut Vec<Map<String, Value>>,
    navaid_lookup: &mut Vec<Map<String, Value>>,
    navaid_coords: &mut FxHashMap<i64, (f64, f64)>,
    navaid_ref_index: &mut FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    nav_key_counts: &mut FxHashMap<(String, i64, String), i64>,
    collocated_records: &mut Vec<CollocatedNavaidRecord>,
) {
    let NavaidBuildParams {
        id,
        tag,
        ident,
        type_code,
        name,
        freq,
        usage,
        latitude,
        longitude,
        elevation,
        slaved_var,
        icao_code,
        airport_ident,
    } = params;

    let mut nav_map = Map::with_capacity(11);
    nav_map.insert("ID".to_string(), Value::Number(Number::from(id)));
    nav_map.insert("Ident".to_string(), Value::String(ident.clone()));
    nav_map.insert("Type".to_string(), Value::Number(Number::from(type_code)));
    nav_map.insert("Name".to_string(), Value::String(name.clone()));
    nav_map.insert("Freq".to_string(), Value::Number(Number::from(freq)));
    nav_map.insert("Channel".to_string(), Value::String(String::new()));
    nav_map.insert("Usage".to_string(), Value::String(usage.to_string()));
    nav_map.insert("Latitude".to_string(), json_float(latitude));
    nav_map.insert("Longitude".to_string(), json_float(longitude));
    nav_map.insert(
        "Elevation".to_string(),
        Value::Number(Number::from(elevation)),
    );
    nav_map.insert("SlavedVar".to_string(), json_float(slaved_var));
    navaids.push(nav_map);

    let key_entry = nav_key_counts
        .entry((ident.clone(), type_code, icao_code.clone()))
        .or_insert(0);
    *key_entry += 1;
    let nav_key_code = *key_entry;

    let mut lookup_map = Map::with_capacity(5);
    lookup_map.insert("Ident".to_string(), Value::String(ident.clone()));
    lookup_map.insert("Type".to_string(), Value::Number(Number::from(type_code)));
    lookup_map.insert("Country".to_string(), Value::String(icao_code.clone()));
    lookup_map.insert(
        "NavKeyCode".to_string(),
        Value::Number(Number::from(nav_key_code)),
    );
    lookup_map.insert("ID".to_string(), Value::Number(Number::from(id)));
    navaid_lookup.push(lookup_map);

    navaid_coords.insert(id, (latitude, longitude));
    navaid_ref_index
        .entry((tag, ident.clone()))
        .or_default()
        .push(RefCandidate {
            id,
            icao_code: icao_code.clone(),
            airport_or_region: airport_ident.clone(),
            latitude,
            longitude,
        });

    collocated_records.push(CollocatedNavaidRecord {
        tag,
        ident,
        name,
        latitude,
        longitude,
        navaid_id: id,
        icao_code,
        airport_ident,
    });
}

fn load_ilses(
    conn: &Connection,
    runway_meta_by_key: &FxHashMap<(String, String), RunwayMeta>,
    ils_dme_keys: &FxHashSet<(String, String)>,
) -> Result<Vec<Map<String, Value>>> {
    let mut stmt = conn.prepare(
        "SELECT airport_identifier, runway_identifier, llz_frequency, gs_angle, \
         llz_latitude, llz_longitude, ils_mls_gls_category, llz_identifier, \
         llz_bearing, gs_elevation \
         FROM tbl_pi_localizers_glideslopes",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row_opt_string(row, 1)?,
            row_opt_f64(row, 2)?.unwrap_or_default(),
            row_opt_f64(row, 3)?.unwrap_or_default(),
            row_opt_f64(row, 4)?.unwrap_or_default(),
            row_opt_f64(row, 5)?.unwrap_or_default(),
            row_opt_string(row, 6)?,
            row_string(row, 7)?,
            row_opt_f64(row, 8)?.unwrap_or_default(),
            row_opt_i64(row, 9)?,
        ))
    })?;

    let mut ilses = Vec::with_capacity(5_000);
    let mut next_id = 1i64;
    for row in rows {
        let (
            airport_ident,
            Some(runway_ident),
            raw_freq,
            gs_angle,
            latitude,
            longitude,
            raw_category,
            ident,
            loc_course,
            gs_elevation,
        ) = row?
        else {
            continue;
        };
        let Some(runway_meta) = runway_meta_by_key.get(&(airport_ident.clone(), runway_ident))
        else {
            continue;
        };

        let id = next_id;
        next_id += 1;
        let has_dme = i64::from(ils_dme_keys.contains(&(airport_ident, ident.clone())));

        let mut ils_map = Map::with_capacity(12);
        ils_map.insert("ID".to_string(), Value::Number(Number::from(id)));
        ils_map.insert(
            "RunwayID".to_string(),
            Value::Number(Number::from(runway_meta.runway_id)),
        );
        ils_map.insert(
            "Freq".to_string(),
            Value::Number(Number::from(dfd::freq_to_packed_bcd(raw_freq))),
        );
        ils_map.insert("GsAngle".to_string(), json_float(gs_angle));
        ils_map.insert("Latitude".to_string(), json_float(latitude));
        ils_map.insert("Longitude".to_string(), json_float(longitude));
        ils_map.insert(
            "Category".to_string(),
            Value::Number(Number::from(dfd::map_ils_category(raw_category.as_deref()))),
        );
        ils_map.insert("Ident".to_string(), Value::String(ident));
        ils_map.insert("LocCourse".to_string(), json_float(loc_course));
        ils_map.insert(
            "CrossingHeight".to_string(),
            Value::Number(Number::from(runway_meta.crossing_height)),
        );
        ils_map.insert(
            "Elevation".to_string(),
            Value::Number(Number::from(gs_elevation.unwrap_or(runway_meta.elevation))),
        );
        ils_map.insert("HasDme".to_string(), Value::Number(Number::from(has_dme)));
        ilses.push(ils_map);
    }

    Ok(ilses)
}

fn load_waypoints(
    conn: &Connection,
    collocated_navaids: &[CollocatedNavaidRecord],
) -> Result<LoadedWaypoints> {
    let total_capacity = 275_000 + collocated_navaids.len();
    let mut waypoints = Vec::with_capacity(total_capacity);
    let mut waypoint_lookup = Vec::with_capacity(total_capacity);
    let mut waypoint_coords = fast_map(total_capacity);
    let mut waypoint_ref_index: FxHashMap<(&'static str, String), Vec<RefCandidate>> =
        fast_map(total_capacity);
    let mut waypoint_candidates: FxHashMap<String, Vec<WaypointCandidate>> =
        fast_map(total_capacity / 2);
    let mut next_id = 1i64;

    for (tag, table, select_sql) in [
        (
            "EA",
            "tbl_ea_enroute_waypoints",
            "SELECT waypoint_identifier, waypoint_name, waypoint_latitude, waypoint_longitude, \
             icao_code, '' FROM tbl_ea_enroute_waypoints",
        ),
        (
            "PC",
            "tbl_pc_terminal_waypoints",
            "SELECT waypoint_identifier, waypoint_name, waypoint_latitude, waypoint_longitude, \
             icao_code, region_code FROM tbl_pc_terminal_waypoints",
        ),
    ] {
        let mut stmt = conn
            .prepare(select_sql)
            .with_context(|| format!("读取 {table} 失败"))?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row_string(row, 1)?,
                row_opt_f64(row, 2)?,
                row_opt_f64(row, 3)?,
                row_opt_string(row, 4)?.unwrap_or_default(),
                row_opt_string(row, 5)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (ident, name, Some(latitude), Some(longitude), icao_code, region_code) = row?
            else {
                continue;
            };
            let id = next_id;
            next_id += 1;
            push_waypoint_entry(
                WaypointEntryParams {
                    id,
                    tag,
                    ident,
                    name,
                    latitude,
                    longitude,
                    navaid_id: None,
                    collocated: 0,
                    icao_code,
                    airport_or_region: region_code,
                },
                &mut waypoints,
                &mut waypoint_lookup,
                &mut waypoint_coords,
                &mut waypoint_ref_index,
                &mut waypoint_candidates,
            );
        }
    }

    for navaid in collocated_navaids {
        let id = next_id;
        next_id += 1;
        push_waypoint_entry(
            WaypointEntryParams {
                id,
                tag: navaid.tag,
                ident: navaid.ident.clone(),
                name: navaid.name.clone(),
                latitude: navaid.latitude,
                longitude: navaid.longitude,
                navaid_id: Some(navaid.navaid_id),
                collocated: 1,
                icao_code: navaid.icao_code.clone(),
                airport_or_region: navaid.airport_ident.clone(),
            },
            &mut waypoints,
            &mut waypoint_lookup,
            &mut waypoint_coords,
            &mut waypoint_ref_index,
            &mut waypoint_candidates,
        );
    }

    Ok(LoadedWaypoints {
        waypoints,
        waypoint_lookup,
        waypoint_coords,
        waypoint_ref_index,
        waypoint_candidates,
    })
}

struct WaypointEntryParams {
    id: i64,
    tag: &'static str,
    ident: String,
    name: String,
    latitude: f64,
    longitude: f64,
    navaid_id: Option<i64>,
    collocated: i64,
    icao_code: String,
    airport_or_region: String,
}

fn push_waypoint_entry(
    params: WaypointEntryParams,
    waypoints: &mut Vec<Map<String, Value>>,
    waypoint_lookup: &mut Vec<Map<String, Value>>,
    waypoint_coords: &mut FxHashMap<i64, (f64, f64)>,
    waypoint_ref_index: &mut FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    waypoint_candidates: &mut FxHashMap<String, Vec<WaypointCandidate>>,
) {
    let WaypointEntryParams {
        id,
        tag,
        ident,
        name,
        latitude,
        longitude,
        navaid_id,
        collocated,
        icao_code,
        airport_or_region,
    } = params;

    let mut wpt_map = Map::with_capacity(7);
    wpt_map.insert("ID".to_string(), Value::Number(Number::from(id)));
    wpt_map.insert("Ident".to_string(), Value::String(ident.clone()));
    wpt_map.insert("Name".to_string(), Value::String(name));
    wpt_map.insert("Latitude".to_string(), json_float(latitude));
    wpt_map.insert("NavaidID".to_string(), json_opt_i64(navaid_id));
    wpt_map.insert("Longitude".to_string(), json_float(longitude));
    wpt_map.insert(
        "Collocated".to_string(),
        Value::Number(Number::from(collocated)),
    );
    waypoints.push(wpt_map);

    let mut lookup_map = Map::with_capacity(3);
    lookup_map.insert("Ident".to_string(), Value::String(ident.clone()));
    lookup_map.insert("Country".to_string(), Value::String(icao_code.clone()));
    lookup_map.insert("ID".to_string(), Value::Number(Number::from(id)));
    waypoint_lookup.push(lookup_map);

    waypoint_coords.insert(id, (latitude, longitude));
    waypoint_ref_index
        .entry((tag, ident.clone()))
        .or_default()
        .push(RefCandidate {
            id,
            icao_code,
            airport_or_region,
            latitude,
            longitude,
        });

    let trimmed = ident.trim();
    if !trimmed.is_empty() {
        waypoint_candidates
            .entry(trimmed.to_string())
            .or_default()
            .push(WaypointCandidate {
                id,
                latitude,
                longitude,
            });
    }
}

fn load_procedures(
    conn: &Connection,
    airport_id_by_icao: &FxHashMap<String, i64>,
    airport_icao_code_by_icao: &FxHashMap<String, String>,
    runway_meta_by_key: &FxHashMap<(String, String), RunwayMeta>,
    runways_by_airport: &FxHashMap<String, Vec<String>>,
    waypoint_ref_index: &FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    navaid_ref_index: &FxHashMap<(&'static str, String), Vec<RefCandidate>>,
) -> Result<Vec<CatalogProcedure>> {
    const TABLES: [(&str, i64); 3] = [("tbl_pd_sids", 2), ("tbl_pe_stars", 1), ("tbl_pf_iaps", 3)];

    let mut procedures = Vec::new();
    for (table, proc_code) in TABLES {
        let after_rowid = dfd::area_tail_start_rowid(conn, table)?;
        let raw_legs = fetch_dfd_proc_legs(conn, table, after_rowid)?;

        let mut groups: Vec<(String, String, Vec<RawDfdProcLeg>)> = Vec::new();
        let mut index_by_key: FxHashMap<(String, String), usize> = fast_map(2_048);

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

        for (airport_ident, proc_ident, group_legs) in groups {
            if let Some(proc_def) = build_catalog_procedure(GroupedProcedureInput {
                proc_code,
                airport_ident: &airport_ident,
                proc_ident: &proc_ident,
                raw_legs: group_legs,
                airport_id_by_icao,
                airport_icao_code_by_icao,
                runway_meta_by_key,
                runways_by_airport,
                waypoint_ref_index,
                navaid_ref_index,
            }) {
                procedures.push(proc_def);
            }
        }
    }

    Ok(procedures)
}

fn fetch_dfd_proc_legs(
    conn: &Connection,
    table: &str,
    after_rowid: Option<i64>,
) -> Result<Vec<RawDfdProcLeg>> {
    let filter = if after_rowid.is_some() {
        " WHERE rowid > ?"
    } else {
        ""
    };
    let sql = format!(
        "SELECT airport_identifier, procedure_identifier, route_type, transition_identifier, \
         path_termination, waypoint_identifier, waypoint_icao_code, waypoint_ref_table, \
         waypoint_latitude, waypoint_longitude, turn_direction, recommended_navaid, \
         recommended_navaid_icao_code, recommended_navaid_ref_table, recommended_navaid_latitude, \
         recommended_navaid_longitude, theta, rho, course, distance_time, \
         route_distance_holding_distance_time, altitude_description, altitude1, altitude2, \
         vertical_angle, waypoint_description_code, speed_limit, center_waypoint, \
         center_waypoint_icao_code, center_waypoint_ref_table, center_waypoint_latitude, \
         center_waypoint_longitude \
         FROM {table}{filter}"
    );
    let mut stmt = conn
        .prepare(&sql)
        .with_context(|| format!("读取 {table} 失败"))?;
    let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<RawDfdProcLeg> {
        Ok(RawDfdProcLeg {
            airport_ident: row.get(0)?,
            proc_ident: row.get(1)?,
            route_type: row.get(2)?,
            transition: row_opt_string(row, 3)?,
            path_termination: row.get(4)?,
            wpt_ident: row_opt_string(row, 5)?,
            wpt_icao_code: row_opt_string(row, 6)?,
            wpt_ref_table: row_opt_string(row, 7)?,
            wpt_lat: row_opt_f64(row, 8)?,
            wpt_lon: row_opt_f64(row, 9)?,
            turn_dir: row_opt_string(row, 10)?,
            nav_ident: row_opt_string(row, 11)?,
            nav_icao_code: row_opt_string(row, 12)?,
            nav_ref_table: row_opt_string(row, 13)?,
            nav_lat: row_opt_f64(row, 14)?,
            nav_lon: row_opt_f64(row, 15)?,
            theta: row_opt_f64(row, 16)?,
            rho: row_opt_f64(row, 17)?,
            course: row_opt_f64(row, 18)?,
            distance_time: row_opt_f64(row, 19)?,
            route_dist_hold_time: row_opt_string(row, 20)?,
            alt_desc: row_opt_string(row, 21)?,
            alt1: row_opt_i64(row, 22)?,
            alt2: row_opt_i64(row, 23)?,
            vertical_angle: row_opt_f64(row, 24)?,
            wpt_desc_code: row_opt_string(row, 25)?,
            speed_limit: row_opt_i64(row, 26)?,
            center_ident: row_opt_string(row, 27)?,
            center_icao_code: row_opt_string(row, 28)?,
            center_ref_table: row_opt_string(row, 29)?,
            center_lat: row_opt_f64(row, 30)?,
            center_lon: row_opt_f64(row, 31)?,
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

fn build_catalog_procedure(input: GroupedProcedureInput<'_>) -> Option<CatalogProcedure> {
    let GroupedProcedureInput {
        proc_code,
        airport_ident,
        proc_ident,
        raw_legs,
        airport_id_by_icao,
        airport_icao_code_by_icao,
        runway_meta_by_key,
        runways_by_airport,
        waypoint_ref_index,
        navaid_ref_index,
    } = input;

    let &airport_id = airport_id_by_icao.get(airport_ident)?;
    let airport_icao_code = airport_icao_code_by_icao
        .get(airport_ident)
        .map(String::as_str);
    let airport_runways = runways_by_airport
        .get(airport_ident)
        .map_or(&[][..], Vec::as_slice);

    let mut legs = Vec::with_capacity(raw_legs.len());
    let mut distinct_rwys = Vec::new();
    let mut fallback_pg_ident: Option<&str> = None;
    let mut approach_route_type: Option<&str> = None;

    type TransitionGroup = (Vec<String>, Vec<CatalogTerminalLeg>);
    let mut transition_groups: Vec<TransitionGroup> = Vec::new();
    let mut group_indices: FxHashMap<(String, String), usize> = fast_map(8);

    for raw in &raw_legs {
        if proc_code == 3 && approach_route_type.is_none() && raw.route_type != "A" {
            approach_route_type = Some(raw.route_type.as_str());
        }
        if fallback_pg_ident.is_none() && raw.wpt_ref_table.as_deref() == Some("PG") {
            fallback_pg_ident = raw.wpt_ident.as_deref();
        }

        let wpt_id = if dfd::is_waypoint_ref_table(raw.wpt_ref_table.as_deref()) {
            resolve_ref_id(ResolveRefQuery {
                ref_index: waypoint_ref_index,
                fallback_tags: &["EA", "PC", "D ", "DB", "PN"],
                preferred_tag: raw.wpt_ref_table.as_deref(),
                ident: raw.wpt_ident.as_deref(),
                target_icao_code: raw.wpt_icao_code.as_deref().or(airport_icao_code),
                leg_airport: airport_ident,
                lat: raw.wpt_lat,
                lon: raw.wpt_lon,
            })
        } else {
            None
        };

        let nav_id = if dfd::is_recommended_navaid_table(raw.nav_ref_table.as_deref()) {
            resolve_ref_id(ResolveRefQuery {
                ref_index: navaid_ref_index,
                fallback_tags: &["D ", "DB", "PN"],
                preferred_tag: raw.nav_ref_table.as_deref(),
                ident: raw.nav_ident.as_deref(),
                target_icao_code: raw.nav_icao_code.as_deref().or(airport_icao_code),
                leg_airport: airport_ident,
                lat: raw.nav_lat,
                lon: raw.nav_lon,
            })
        } else {
            None
        };

        let (center_id, center_lat, center_lon) = if dfd::is_center_waypoint_leg(
            &raw.path_termination,
            raw.center_ref_table.as_deref(),
        ) {
            let cid = if dfd::is_waypoint_ref_table(raw.center_ref_table.as_deref()) {
                resolve_ref_id(ResolveRefQuery {
                    ref_index: waypoint_ref_index,
                    fallback_tags: &["PC", "EA", "D ", "DB", "PN"],
                    preferred_tag: raw.center_ref_table.as_deref(),
                    ident: raw.center_ident.as_deref(),
                    target_icao_code: raw.center_icao_code.as_deref().or(airport_icao_code),
                    leg_airport: airport_ident,
                    lat: raw.center_lat,
                    lon: raw.center_lon,
                })
            } else {
                None
            };
            (cid, raw.center_lat, raw.center_lon)
        } else {
            (None, None, None)
        };

        let alt = dfd::format_leg_altitude(
            raw.wpt_desc_code.as_deref(),
            raw.alt_desc.as_deref(),
            raw.alt1,
            raw.alt2,
        );
        let vnav = dfd::convert_vertical_angle(raw.vertical_angle);
        let distance =
            dfd::convert_leg_distance(raw.distance_time, raw.route_dist_hold_time.as_deref());
        let is_fly_over = i64::from(dfd::is_fly_over(raw.wpt_desc_code.as_deref()));

        let raw_trans = raw.transition.as_deref().map(str::trim).unwrap_or_default();
        let effective_key = if raw_trans.is_empty() {
            if proc_code != 3 && matches!(raw.route_type.as_str(), "2" | "5") {
                "ALL".to_string()
            } else {
                String::new()
            }
        } else {
            raw_trans.to_string()
        };

        let leg_template = CatalogTerminalLeg {
            leg_type: raw.route_type.clone(),
            transition: String::new(),
            track_code: Some(raw.path_termination.clone()),
            wpt_id,
            wpt_lat: raw.wpt_lat,
            wpt_lon: raw.wpt_lon,
            turn_dir: raw.turn_dir.clone(),
            nav_id,
            nav_lat: raw.nav_lat,
            nav_lon: raw.nav_lon,
            nav_bear: raw.theta,
            nav_dist: raw.rho,
            course: raw.course,
            distance,
            alt,
            vnav,
            center_id,
            center_lat,
            center_lon,
            is_fly_over,
            speed_limit: raw.speed_limit,
        };

        let key = (raw.route_type.clone(), effective_key.clone());
        if let Some(&idx) = group_indices.get(&key) {
            transition_groups[idx].1.push(leg_template);
        } else {
            let expanded = if raw_trans.is_empty() {
                vec![effective_key]
            } else {
                dfd::expand_runway_transition(raw_trans, airport_runways)
            };
            let idx = transition_groups.len();
            group_indices.insert(key, idx);
            transition_groups.push((expanded, vec![leg_template]));
        }
    }

    for (transitions, group_legs) in transition_groups {
        for transition in transitions {
            if proc_code != 3 && transition.starts_with("RW") {
                let stripped = dfd::strip_runway_prefix(&transition).to_string();
                if !distinct_rwys.iter().any(|existing| existing == &stripped) {
                    distinct_rwys.push(stripped);
                }
            }

            for template in &group_legs {
                let mut leg = template.clone();
                leg.transition = transition.clone();
                legs.push(leg);
            }
        }
    }

    let rwy = if proc_code == 3 {
        dfd::extract_iap_runway(proc_ident, fallback_pg_ident)
    } else if distinct_rwys.len() == 1 {
        distinct_rwys.into_iter().next()
    } else {
        None
    };
    let rwy_id = rwy.as_deref().and_then(|stripped| {
        let full = format!("RW{stripped}");
        runway_meta_by_key
            .get(&(airport_ident.to_string(), full))
            .map(|meta| meta.runway_id)
    });
    let full_name = if proc_code == 3 {
        dfd::format_iap_full_name(proc_ident, approach_route_type, rwy.as_deref())
    } else {
        proc_ident.to_string()
    };

    Some(CatalogProcedure {
        airport_id,
        proc_code,
        icao: airport_ident.to_string(),
        full_name,
        name: proc_ident.to_string(),
        rwy,
        rwy_id,
        legs,
    })
}

struct ResolveRefQuery<'a> {
    ref_index: &'a FxHashMap<(&'static str, String), Vec<RefCandidate>>,
    fallback_tags: &'a [&'static str],
    preferred_tag: Option<&'a str>,
    ident: Option<&'a str>,
    target_icao_code: Option<&'a str>,
    leg_airport: &'a str,
    lat: Option<f64>,
    lon: Option<f64>,
}

fn resolve_ref_id(query: ResolveRefQuery<'_>) -> Option<i64> {
    let ident = query.ident?.trim();
    if ident.is_empty() {
        return None;
    }

    if let Some(tag) = query.preferred_tag
        && let Some(candidates) = query.ref_index.get(&(tag, ident.to_string()))
        && let Some(best) = pick_best_candidate(
            candidates,
            query.target_icao_code,
            query.leg_airport,
            query.lat,
            query.lon,
        )
    {
        return Some(best);
    }

    for &tag in query.fallback_tags {
        if query.preferred_tag == Some(tag) {
            continue;
        }
        if let Some(candidates) = query.ref_index.get(&(tag, ident.to_string()))
            && let Some(best) = pick_best_candidate(
                candidates,
                query.target_icao_code,
                query.leg_airport,
                query.lat,
                query.lon,
            )
        {
            return Some(best);
        }
    }

    None
}

fn pick_best_candidate(
    candidates: &[RefCandidate],
    target_icao_code: Option<&str>,
    leg_airport: &str,
    lat: Option<f64>,
    lon: Option<f64>,
) -> Option<i64> {
    if candidates.is_empty() {
        return None;
    }
    if let [only] = candidates {
        return Some(only.id);
    }

    if let (Some(target_lat), Some(target_lon)) = (lat, lon) {
        return candidates
            .iter()
            .min_by(|left, right| {
                let d_left = coord_dist_sq(target_lat, target_lon, left.latitude, left.longitude);
                let d_right =
                    coord_dist_sq(target_lat, target_lon, right.latitude, right.longitude);
                d_left
                    .total_cmp(&d_right)
                    .then_with(|| {
                        let left_ap = left.airport_or_region == leg_airport;
                        let right_ap = right.airport_or_region == leg_airport;
                        right_ap.cmp(&left_ap)
                    })
                    .then_with(|| {
                        let left_icao = target_icao_code == Some(left.icao_code.as_str());
                        let right_icao = target_icao_code == Some(right.icao_code.as_str());
                        right_icao.cmp(&left_icao)
                    })
            })
            .map(|candidate| candidate.id);
    }

    candidates
        .iter()
        .find(|c| c.airport_or_region == leg_airport)
        .or_else(|| {
            candidates
                .iter()
                .find(|c| target_icao_code == Some(c.icao_code.as_str()))
        })
        .or_else(|| candidates.first())
        .map(|candidate| candidate.id)
}

fn coord_dist_sq(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let dlat = lat1 - lat2;
    let dlon = lon1 - lon2;
    dlat.mul_add(dlat, dlon * dlon)
}
