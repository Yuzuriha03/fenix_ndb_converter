use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use serde::ser::{Serialize, SerializeStruct, Serializer};
use serde_json::{Number, Value};

use crate::tfdi::db_json::normalize_numberish_json;
use crate::tfdi::dfd_source::{CatalogTerminalLeg, DfdCatalog, ResolvedTerminals};
use crate::tfdi::stats::{PhaseDurations, TerminalLegExportStats, TerminalLegTimingBreakdown};
use crate::tfdi::waypoints::{NavaidIdIndex, ReferenceIdIndex, WaypointIdIndex};

const PROCEDURE_LEG_JSON_BUFFER_CAPACITY: usize = 16 * 1024;

thread_local! {
    static TERMINAL_LEG_JSON_SCRATCH: RefCell<Vec<u8>> =
        RefCell::new(Vec::with_capacity(PROCEDURE_LEG_JSON_BUFFER_CAPACITY));
}

fn fast_hash_map_with_capacity<K, V>(capacity: usize) -> FxHashMap<K, V> {
    FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher)
}

fn fast_hash_set<T>() -> FxHashSet<T> {
    FxHashSet::default()
}

pub(crate) struct TerminalLegExportParams<'a> {
    pub(crate) catalog: &'a DfdCatalog,
    pub(crate) resolved_terminals: &'a ResolvedTerminals,
    pub(crate) extra_excluded_existing_terminals: bool,
    pub(crate) start_terminal_id: i64,
    pub(crate) output_dir: &'a Path,
    pub(crate) waypoint_id_index: &'a WaypointIdIndex,
    pub(crate) navaid_id_index: &'a NavaidIdIndex,
}

#[derive(Clone, Debug)]
pub(crate) struct TerminalLegRecord {
    id: i64,
    terminal_id: i64,
    leg_type: Value,
    transition: Value,
    track_code: Value,
    wpt_id: Value,
    wpt_id_num: Option<i64>,
    wpt_lat: Value,
    wpt_lon: Value,
    turn_dir: Value,
    nav_id: Value,
    nav_id_num: Option<i64>,
    nav_lat: Value,
    nav_lon: Value,
    nav_bear: Value,
    nav_dist: Value,
    course: Value,
    distance: Value,
    alt: Value,
    vnav: Value,
    vnav_num: Option<f64>,
    center_id: Value,
    center_id_num: Option<i64>,
    center_lat: Value,
    center_lon: Value,
    is_fly_over: Value,
    is_fly_over_num: Option<i64>,
    speed_limit: Value,
    speed_limit_num: Option<i64>,
    is_faf: i64,
    is_map: i64,
}

fn opt_f64_json(value: Option<f64>) -> Value {
    let raw = value
        .and_then(Number::from_f64)
        .map_or(Value::Null, Value::Number);
    normalize_numberish_json(&raw)
}

impl TerminalLegRecord {
    pub(crate) fn from_catalog(id: i64, terminal_id: i64, leg: &CatalogTerminalLeg) -> Self {
        let wpt_id = leg
            .wpt_id
            .map_or(Value::Null, |v| Value::Number(Number::from(v)));
        let nav_id = leg
            .nav_id
            .map_or(Value::Null, |v| Value::Number(Number::from(v)));
        let center_id = leg
            .center_id
            .map_or(Value::Null, |v| Value::Number(Number::from(v)));
        let alt = leg
            .alt
            .as_deref()
            .map_or(Value::Null, |v| Value::String(v.to_string()));
        let is_map = matches!(&alt, Value::String(text) if text == "MAP");
        let vnav = leg
            .vnav
            .and_then(Number::from_f64)
            .map_or(Value::Null, |n| normalize_numberish_json(&Value::Number(n)));
        let is_fly_over = Value::Number(Number::from(leg.is_fly_over));
        let speed_limit = leg
            .speed_limit
            .map_or(Value::Null, |v| Value::Number(Number::from(v)));

        Self {
            id,
            terminal_id,
            leg_type: normalize_numberish_json(&Value::String(leg.leg_type.clone())),
            transition: Value::String(leg.transition.clone()),
            track_code: leg
                .track_code
                .as_deref()
                .map_or(Value::Null, |v| Value::String(v.to_string())),
            wpt_id,
            wpt_id_num: leg.wpt_id,
            wpt_lat: opt_f64_json(leg.wpt_lat),
            wpt_lon: opt_f64_json(leg.wpt_lon),
            turn_dir: leg
                .turn_dir
                .as_deref()
                .map_or(Value::Null, |v| Value::String(v.to_string())),
            nav_id,
            nav_id_num: leg.nav_id,
            nav_lat: opt_f64_json(leg.nav_lat),
            nav_lon: opt_f64_json(leg.nav_lon),
            nav_bear: opt_f64_json(leg.nav_bear),
            nav_dist: opt_f64_json(leg.nav_dist),
            course: opt_f64_json(leg.course),
            distance: opt_f64_json(leg.distance),
            alt,
            vnav_num: leg.vnav,
            vnav,
            center_id,
            center_id_num: leg.center_id,
            center_lat: opt_f64_json(leg.center_lat),
            center_lon: opt_f64_json(leg.center_lon),
            is_fly_over_num: Some(leg.is_fly_over),
            is_fly_over,
            speed_limit_num: leg.speed_limit,
            speed_limit,
            is_faf: 0,
            is_map: if is_map { -1 } else { 0 },
        }
    }

    fn fill_coordinates(
        &mut self,
        runway_ids_by_terminal: &FxHashMap<i64, i64>,
        runway_coords: &FxHashMap<i64, (f64, f64)>,
        waypoint_coords: &FxHashMap<i64, (f64, f64)>,
        navaid_coords: &FxHashMap<i64, (f64, f64)>,
    ) {
        let missing_wpt = value_is_null(&self.wpt_id)
            && value_is_null(&self.wpt_lat)
            && value_is_null(&self.wpt_lon);
        if missing_wpt && self.is_map == -1 {
            if let Some(runway_id) = runway_ids_by_terminal.get(&self.terminal_id)
                && let Some(coords) = runway_coords.get(runway_id)
            {
                self.wpt_lat = rounded_number_value(coords.0);
                self.wpt_lon = rounded_number_value(coords.1);
            }
            return;
        }

        if should_fill_value(&self.wpt_id, &self.wpt_lat, &self.wpt_lon) {
            if let Some(point_id) = self.wpt_id_num
                && let Some(coords) = waypoint_coords.get(&point_id)
            {
                self.wpt_lat = rounded_number_value(coords.0);
                self.wpt_lon = rounded_number_value(coords.1);
            }
            return;
        }

        if should_fill_value(&self.center_id, &self.center_lat, &self.center_lon) {
            if let Some(point_id) = self.center_id_num
                && let Some(coords) = waypoint_coords.get(&point_id)
            {
                self.center_lat = rounded_number_value(coords.0);
                self.center_lon = rounded_number_value(coords.1);
            }
            return;
        }

        if should_fill_value(&self.nav_id, &self.nav_lat, &self.nav_lon)
            && let Some(point_id) = self.nav_id_num
            && let Some(coords) = navaid_coords.get(&point_id)
        {
            self.nav_lat = rounded_number_value(coords.0);
            self.nav_lon = rounded_number_value(coords.1);
        }
    }

    const fn vnav(&self) -> Option<f64> {
        self.vnav_num
    }

    fn remap_reference_ids(
        &mut self,
        waypoint_id_index: &WaypointIdIndex,
        navaid_id_index: &NavaidIdIndex,
    ) {
        remap_leg_id_value(&mut self.wpt_id, &mut self.wpt_id_num, waypoint_id_index);
        remap_leg_id_value(&mut self.nav_id, &mut self.nav_id_num, navaid_id_index);
        remap_leg_id_value(
            &mut self.center_id,
            &mut self.center_id_num,
            waypoint_id_index,
        );
    }
}

impl Serialize for TerminalLegRecord {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("TerminalLegRecord", 25)?;
        state.serialize_field("ID", &self.id)?;
        state.serialize_field("TerminalID", &self.terminal_id)?;
        state.serialize_field("Type", &self.leg_type)?;
        state.serialize_field("Transition", &TextOrEmpty(&self.transition))?;
        state.serialize_field("TrackCode", &self.track_code)?;
        state.serialize_field("WptID", &self.wpt_id)?;
        state.serialize_field("WptLat", &self.wpt_lat)?;
        state.serialize_field("WptLon", &self.wpt_lon)?;
        state.serialize_field("TurnDir", &TextOrEmpty(&self.turn_dir))?;
        state.serialize_field("NavID", &self.nav_id)?;
        state.serialize_field("NavLat", &self.nav_lat)?;
        state.serialize_field("NavLon", &self.nav_lon)?;
        state.serialize_field("NavBear", &self.nav_bear)?;
        state.serialize_field("NavDist", &self.nav_dist)?;
        state.serialize_field("Course", &self.course)?;
        state.serialize_field("Distance", &self.distance)?;
        state.serialize_field("Alt", &TextOrEmpty(&self.alt))?;
        state.serialize_field("Vnav", &self.vnav)?;
        state.serialize_field("CenterID", &self.center_id)?;
        state.serialize_field("CenterLat", &self.center_lat)?;
        state.serialize_field("CenterLon", &self.center_lon)?;
        state.serialize_field(
            "IsFlyOver",
            &FlyOverOutput {
                value: &self.is_fly_over,
                numeric: self.is_fly_over_num,
            },
        )?;
        state.serialize_field(
            "SpeedLimit",
            &SpeedLimitOutput {
                value: &self.speed_limit,
                numeric: self.speed_limit_num,
            },
        )?;
        state.serialize_field("IsFAF", &self.is_faf)?;
        state.serialize_field("IsMAP", &self.is_map)?;
        state.end()
    }
}

struct TextOrEmpty<'a>(&'a Value);

impl Serialize for TextOrEmpty<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if self.0.is_null() {
            serializer.serialize_str("")
        } else {
            self.0.serialize(serializer)
        }
    }
}

struct FlyOverOutput<'a> {
    value: &'a Value,
    numeric: Option<i64>,
}

impl Serialize for FlyOverOutput<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if self.numeric == Some(1) {
            serializer.serialize_i64(-1)
        } else {
            self.value.serialize(serializer)
        }
    }
}

struct SpeedLimitOutput<'a> {
    value: &'a Value,
    numeric: Option<i64>,
}

impl Serialize for SpeedLimitOutput<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if let Some(value) = self.numeric {
            serializer.serialize_i64(value)
        } else {
            self.value.serialize(serializer)
        }
    }
}

pub(crate) fn export_terminal_legs(
    params: TerminalLegExportParams<'_>,
) -> Result<TerminalLegExportStats> {
    let TerminalLegExportParams {
        catalog,
        resolved_terminals,
        extra_excluded_existing_terminals,
        start_terminal_id,
        output_dir,
        waypoint_id_index,
        navaid_id_index,
    } = params;

    let cleanup_required = procedure_dir_has_existing_files_from(output_dir, start_terminal_id)?
        || resolved_terminals.has_excluded_existing_terminals
        || extra_excluded_existing_terminals;
    let files_may_already_exist = cleanup_required;

    let db_read_start = Instant::now();
    let t_terminal_legs = Instant::now();
    let mut terminal_legs = resolved_terminals.terminal_legs.clone();
    let db_terminal_legs = t_terminal_legs.elapsed();

    let t_terminal_metadata = Instant::now();
    let runway_ids_by_terminal = &resolved_terminals.runway_ids_by_terminal;
    let db_terminal_metadata = t_terminal_metadata.elapsed();

    let waypoint_ids = collect_waypoint_reference_ids(&terminal_legs);
    let navaid_ids = collect_navaid_reference_ids(&terminal_legs);

    let t_runway_coords = Instant::now();
    let runway_coords = catalog.runway_coords();
    let db_runway_coords = t_runway_coords.elapsed();

    let t_waypoint_coords = Instant::now();
    let waypoint_coords = map_output_coordinates(catalog.waypoint_coords(), &waypoint_ids, |id| {
        waypoint_id_index.output_id_for_db(id)
    });
    let navaid_coords = map_output_coordinates(catalog.navaid_coords(), &navaid_ids, |id| {
        navaid_id_index.output_id_for_db(id)
    });
    let db_waypoint_coords = t_waypoint_coords.elapsed();

    remap_terminal_leg_reference_ids(&mut terminal_legs, waypoint_id_index, navaid_id_index);
    let mut detail = TerminalLegTimingBreakdown {
        db_terminal_legs,
        db_terminal_metadata,
        db_runway_coords,
        db_waypoint_coords,
        ..Default::default()
    };
    let db_read_time = db_read_start.elapsed();
    let row_count = terminal_legs.len();

    let json_transform_time = std::time::Duration::default();
    detail.group_rows = std::time::Duration::default();

    let json_write_start = Instant::now();
    let file_count = write_terminal_leg_files(
        output_dir,
        files_may_already_exist,
        terminal_legs,
        runway_ids_by_terminal,
        runway_coords,
        &waypoint_coords,
        &navaid_coords,
    )?;

    if cleanup_required {
        let cleanup_start = Instant::now();
        let _ =
            cleanup_extra_procedure_files(output_dir, &resolved_terminals.allowed_terminal_ids)?;
        detail.cleanup_files = cleanup_start.elapsed();
    }

    Ok(TerminalLegExportStats {
        row_count,
        file_count,
        phase: PhaseDurations {
            db_read: db_read_time,
            json_transform: json_transform_time,
            json_write: json_write_start.elapsed(),
        },
        detail,
    })
}

fn write_terminal_leg_files(
    output_dir: &Path,
    files_may_already_exist: bool,
    terminal_legs: Vec<TerminalLegRecord>,
    runway_ids_by_terminal: &FxHashMap<i64, i64>,
    runway_coords: &FxHashMap<i64, (f64, f64)>,
    waypoint_coords: &FxHashMap<i64, (f64, f64)>,
    navaid_coords: &FxHashMap<i64, (f64, f64)>,
) -> Result<usize> {
    let mut grouped_legs = group_terminal_legs_by_terminal(terminal_legs);
    let file_count = grouped_legs.len();
    let chunk_size = (grouped_legs.len() / (rayon::current_num_threads() * 4)).clamp(16, 128);

    grouped_legs
        .par_chunks_mut(chunk_size)
        .try_for_each(|chunk| {
            for (terminal_id, legs) in chunk {
                for leg in legs.iter_mut() {
                    leg.fill_coordinates(
                        runway_ids_by_terminal,
                        runway_coords,
                        waypoint_coords,
                        navaid_coords,
                    );
                }
                mark_final_approach_fix(legs);
                let output_path = output_dir
                    .join("ProcedureLegs")
                    .join(format!("TermID_{terminal_id}.json"));
                write_terminal_leg_json_file(&output_path, legs, files_may_already_exist)?;
            }
            Ok::<_, anyhow::Error>(())
        })?;

    Ok(file_count)
}

fn write_terminal_leg_json_file(
    output_path: &Path,
    legs: &[TerminalLegRecord],
    files_may_already_exist: bool,
) -> Result<()> {
    TERMINAL_LEG_JSON_SCRATCH.with(|scratch| {
        let mut encoded = scratch.borrow_mut();
        encoded.clear();
        serde_json::to_writer(&mut *encoded, legs).with_context(|| {
            format!(
                "failed to encode terminal leg json: {}",
                output_path.display()
            )
        })?;

        if files_may_already_exist
            && let Ok(metadata) = fs::metadata(output_path)
            && metadata.len() == encoded.len() as u64
            && let Ok(existing) = fs::read(output_path)
            && existing == *encoded
        {
            return Ok(());
        }

        fs::write(output_path, &*encoded).with_context(|| {
            format!(
                "failed to write terminal leg json: {}",
                output_path.display()
            )
        })
    })
}

fn group_terminal_legs_by_terminal(
    terminal_legs: Vec<TerminalLegRecord>,
) -> Vec<(i64, Vec<TerminalLegRecord>)> {
    let mut groups = Vec::new();
    let mut legs = terminal_legs.into_iter();
    let Some(first) = legs.next() else {
        return groups;
    };

    let mut current_terminal_id = first.terminal_id;
    let mut current_group = vec![first];
    for leg in legs {
        if leg.terminal_id == current_terminal_id {
            current_group.push(leg);
        } else {
            groups.push((current_terminal_id, current_group));
            current_terminal_id = leg.terminal_id;
            current_group = vec![leg];
        }
    }
    groups.push((current_terminal_id, current_group));
    groups
}

fn procedure_dir_has_existing_files_from(output_dir: &Path, min_terminal_id: i64) -> Result<bool> {
    let procedure_dir = output_dir.join("ProcedureLegs");
    if !procedure_dir.exists() {
        return Ok(false);
    }

    for entry in fs::read_dir(&procedure_dir).with_context(|| {
        format!(
            "failed to read ProcedureLegs directory: {}",
            procedure_dir.display()
        )
    })? {
        let entry = entry.with_context(|| {
            format!(
                "failed to read ProcedureLegs entry: {}",
                procedure_dir.display()
            )
        })?;
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(number_text) = file_name
            .strip_prefix("TermID_")
            .and_then(|value| value.strip_suffix(".json"))
        else {
            continue;
        };
        let Ok(terminal_id) = number_text.parse::<i64>() else {
            continue;
        };
        if terminal_id >= min_terminal_id {
            return Ok(true);
        }
    }

    Ok(false)
}

fn cleanup_extra_procedure_files(
    output_dir: &Path,
    allowed_terminal_ids: &FxHashSet<i64>,
) -> Result<usize> {
    let procedure_dir = output_dir.join("ProcedureLegs");
    let mut removed = 0;

    if !procedure_dir.exists() {
        return Ok(0);
    }

    for entry in fs::read_dir(&procedure_dir).with_context(|| {
        format!(
            "failed to read ProcedureLegs directory: {}",
            procedure_dir.display()
        )
    })? {
        let entry = entry.with_context(|| {
            format!(
                "failed to read ProcedureLegs entry: {}",
                procedure_dir.display()
            )
        })?;
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(number_text) = file_name
            .strip_prefix("TermID_")
            .and_then(|v| v.strip_suffix(".json"))
        else {
            continue;
        };
        let Ok(terminal_id) = number_text.parse::<i64>() else {
            continue;
        };
        if !allowed_terminal_ids.contains(&terminal_id) {
            fs::remove_file(entry.path()).with_context(|| {
                format!(
                    "failed to remove stale ProcedureLegs file: {}",
                    entry.path().display()
                )
            })?;
            removed += 1;
        }
    }

    Ok(removed)
}

fn collect_waypoint_reference_ids(terminal_legs: &[TerminalLegRecord]) -> FxHashSet<i64> {
    let mut ids = fast_hash_set();
    for leg in terminal_legs {
        if let Some(id) = leg.wpt_id_num {
            ids.insert(id);
        }
        if let Some(id) = leg.center_id_num {
            ids.insert(id);
        }
    }
    ids
}

fn collect_navaid_reference_ids(terminal_legs: &[TerminalLegRecord]) -> FxHashSet<i64> {
    let mut ids = fast_hash_set();
    for leg in terminal_legs {
        if let Some(id) = leg.nav_id_num {
            ids.insert(id);
        }
    }
    ids
}

fn map_output_coordinates(
    raw_coords: &FxHashMap<i64, (f64, f64)>,
    used_db_ids: &FxHashSet<i64>,
    map_id: impl Fn(i64) -> i64,
) -> FxHashMap<i64, (f64, f64)> {
    let mut remapped = fast_hash_map_with_capacity(used_db_ids.len());
    for &db_id in used_db_ids {
        if let Some(&coords) = raw_coords.get(&db_id) {
            remapped.entry(map_id(db_id)).or_insert(coords);
        }
    }
    remapped
}

fn remap_terminal_leg_reference_ids(
    terminal_legs: &mut [TerminalLegRecord],
    waypoint_id_index: &WaypointIdIndex,
    navaid_id_index: &NavaidIdIndex,
) {
    for leg in terminal_legs {
        leg.remap_reference_ids(waypoint_id_index, navaid_id_index);
    }
}

fn remap_leg_id_value(value: &mut Value, numeric: &mut Option<i64>, id_index: &ReferenceIdIndex) {
    let Some(db_id) = *numeric else {
        return;
    };

    let output_id = id_index.output_id_for_db(db_id);
    if output_id == db_id {
        return;
    }

    *numeric = Some(output_id);
    *value = Value::Number(Number::from(output_id));
}

fn value_is_null(value: &Value) -> bool {
    value.is_null()
}

fn should_fill_value(id_value: &Value, lat_value: &Value, lon_value: &Value) -> bool {
    !id_value.is_null() && lat_value.is_null() && lon_value.is_null()
}

fn rounded_number_value(value: f64) -> Value {
    let rounded = (value * 100_000_000.0).round() / 100_000_000.0;
    Number::from_f64(rounded).map_or(Value::Null, Value::Number)
}

fn mark_final_approach_fix(legs: &mut [TerminalLegRecord]) {
    if legs.len() < 3 {
        return;
    }

    let mut prefix_valid = legs[0]
        .vnav()
        .map_or_else(|| legs[0].vnav.is_null(), |value| value < 2.5);

    for index in 1..(legs.len() - 1) {
        let current_valid = legs[index]
            .vnav()
            .map_or_else(|| legs[index].vnav.is_null(), |value| value < 2.5);
        prefix_valid = prefix_valid && current_valid;
        if !prefix_valid {
            continue;
        }
        if let Some(next_vnav) = legs[index + 1].vnav()
            && next_vnav > 2.5
        {
            legs[index].is_faf = -1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_test_dir(prefix: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}_{unique}"));
        fs::create_dir_all(dir.join("ProcedureLegs")).expect("create ProcedureLegs");
        dir
    }

    #[test]
    fn cleanup_extra_procedure_files_removes_ids_not_in_allowed_set() {
        let output_dir = make_test_dir("fenix2tfdi_cleanup");
        let procedure_dir = output_dir.join("ProcedureLegs");
        let keep_path = procedure_dir.join("TermID_100.json");
        let remove_path = procedure_dir.join("TermID_200.json");
        let ignored_path = procedure_dir.join("not_a_terminal_file.json");

        fs::write(&keep_path, "[]").expect("write keep file");
        fs::write(&remove_path, "[]").expect("write stale file");
        fs::write(&ignored_path, "[]").expect("write ignored file");

        let allowed: FxHashSet<i64> = std::iter::once(100_i64).collect();
        let removed = cleanup_extra_procedure_files(&output_dir, &allowed).expect("cleanup files");

        assert_eq!(removed, 1);
        assert!(keep_path.exists());
        assert!(!remove_path.exists());
        assert!(ignored_path.exists());

        fs::remove_dir_all(&output_dir).expect("remove temp dir");
    }
}
