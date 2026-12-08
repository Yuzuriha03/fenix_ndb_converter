mod airways;
pub mod config;
mod db_json;
mod dfd_source;
pub mod stats;
mod tables;
mod terminal_filters;
mod terminal_legs;
mod waypoints;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rayon::prelude::*;
use rustc_hash::FxHashSet;
use serde_json::{Map, Value};

use airways::{
    AirwayReferenceData, PreloadedAirwayReferenceJson, PreloadedRteSegData,
    PreloadedWaypointCandidates, export_airway_tables, load_airway_reference,
    preload_airway_reference_json, preload_waypoint_candidates,
};
use config::{OutputLocation, detect_start_terminal_id, prepare_output_directory};
use dfd_source::{DfdCatalog, ResolvedTerminals};
use stats::{
    AirwayTimingBreakdown, ExportStats, PhaseDurations, TableExportStats, TerminalLegExportStats,
};
use tables::{ExistingJsonIndex, load_existing_id_index, preload_existing_table_indices};
use terminal_filters::is_excluded_terminal_row;
use terminal_legs::{TerminalLegExportParams, export_terminal_legs};
use waypoints::{
    AirportIdIndex, IlsIdIndex, IlsesExportParams, NavaidIdIndex, RunwayIdIndex,
    TerminalsExportParams, WaypointIdIndex, build_airport_id_index, build_ils_id_index,
    build_navaid_id_index, build_runway_id_index, build_waypoint_id_index,
    export_airport_lookup_table, export_airports_table, export_ilses_table,
    export_navaid_lookup_table, export_navaids_table, export_runways_table, export_terminals_table,
    export_waypoint_lookup_table, export_waypoints_table, load_existing_json_rows,
};

const EXPORT_TABLES: &[&str] = &[
    "Waypoints",
    "Runways",
    "AirportLookup",
    "Airports",
    "Ilses",
    "NavaidLookup",
    "Navaids",
    "Terminals",
    "WaypointLookup",
];

#[derive(Clone, Debug, Default)]
pub struct TfdiOptions {
    pub reference_dir: Option<PathBuf>,
    pub start_terminal_id: Option<i64>,
}

#[derive(Clone, Debug, Default)]
struct OutputPrewarmResult {
    start_terminal_id: Option<i64>,
}

#[derive(Debug)]
pub struct OutputExecutionResult {
    pub output: OutputLocation,
    pub export_stats: ExportStats,
}

type PreloadedTableIndicesByName = HashMap<String, ExistingJsonIndex>;

struct SharedAirwayReferenceContext {
    runtime_reference_dir: Option<PathBuf>,
    airway_reference: AirwayReferenceData,
}

enum AirwayReferenceSource<'a> {
    Shared {
        base_json_dir: Option<&'a Path>,
        airway_reference: &'a AirwayReferenceData,
    },
    PerTarget,
}

struct ExecuteOutputTargetParams<'a> {
    output: OutputLocation,
    prewarmed: Option<&'a OutputPrewarmResult>,
    catalog: &'a DfdCatalog,
    rte_seg_path: &'a Path,
    preloaded_rte_seg: &'a PreloadedRteSegData,
    preloaded_waypoint_candidates: &'a PreloadedWaypointCandidates,
    preloaded_reference_json: Option<PreloadedAirwayReferenceJson>,
    preloaded_existing_indices: Option<PreloadedTableIndicesByName>,
    reference_source: AirwayReferenceSource<'a>,
}

struct ExportDb3ToJsonParams<'a> {
    catalog: &'a DfdCatalog,
    start_terminal_id: i64,
    output_dir: &'a Path,
    base_json_dir: Option<&'a Path>,
    airway_reference: &'a airways::AirwayReferenceData,
    rte_seg_path: &'a Path,
    preloaded_rte_seg: &'a PreloadedRteSegData,
    preloaded_waypoint_candidates: &'a PreloadedWaypointCandidates,
    preloaded_existing_indices: Option<PreloadedTableIndicesByName>,
}

struct ExportRuntimeContext<'a> {
    catalog: &'a DfdCatalog,
    start_terminal_id: i64,
    output_dir: &'a Path,
    base_json_dir: Option<&'a Path>,
    airway_reference: &'a airways::AirwayReferenceData,
    rte_seg_path: &'a Path,
    preloaded_rte_seg: &'a PreloadedRteSegData,
    preloaded_waypoint_candidates: &'a PreloadedWaypointCandidates,
}

struct ReferenceIdIndices {
    airport: AirportIdIndex,
    runway: RunwayIdIndex,
    ils: IlsIdIndex,
    waypoint: WaypointIdIndex,
    navaid: NavaidIdIndex,
}

struct RelatedExportResults {
    table_stats: Vec<TableExportStats>,
    table_export_wall: Duration,
    airway_detail: AirwayTimingBreakdown,
    terminal_leg_stats: TerminalLegExportStats,
    terminal_leg_wall: Duration,
}

impl<'a> ExportDb3ToJsonParams<'a> {
    fn split(self) -> (ExportRuntimeContext<'a>, PreloadedTableIndicesByName) {
        let Self {
            catalog,
            start_terminal_id,
            output_dir,
            base_json_dir,
            airway_reference,
            rte_seg_path,
            preloaded_rte_seg,
            preloaded_waypoint_candidates,
            preloaded_existing_indices,
        } = self;
        (
            ExportRuntimeContext {
                catalog,
                start_terminal_id,
                output_dir,
                base_json_dir,
                airway_reference,
                rte_seg_path,
                preloaded_rte_seg,
                preloaded_waypoint_candidates,
            },
            preloaded_existing_indices.unwrap_or_default(),
        )
    }
}

impl ReferenceIdIndices {
    const fn waypoint_count(&self) -> usize {
        self.airport.db_row_count()
            + self.runway.db_row_count()
            + self.ils.db_row_count()
            + self.waypoint.db_row_count()
            + self.navaid.db_row_count()
    }
}

pub fn run(
    db_path: &Path,
    csv_path: &Path,
    targets: &[OutputLocation],
    options: &TfdiOptions,
) -> Result<Vec<OutputExecutionResult>> {
    if targets.is_empty() {
        bail!("未指定任何 TFDi Nav-Primary 输出目录");
    }

    let total_start = Instant::now();
    let prewarm_handle = start_output_prewarm(targets, options.start_terminal_id);
    let airway_reference_json_prewarm_handle =
        start_airway_reference_json_prewarm(targets, options.reference_dir.as_deref());
    let table_index_prewarm_handle =
        start_table_index_prewarm(targets, options.reference_dir.as_deref());
    let rte_seg_prewarm_handle = start_rte_seg_prewarm(csv_path.to_path_buf());

    let prewarmed_outputs = join_output_prewarm(prewarm_handle)?;
    let mut preloaded_table_indices = join_table_index_prewarm(table_index_prewarm_handle)?;

    let output_results = if targets.len() > 1 && options.reference_dir.is_none() {
        execute_multi_output_run(
            targets,
            db_path,
            csv_path,
            &prewarmed_outputs,
            &mut preloaded_table_indices,
            rte_seg_prewarm_handle,
            airway_reference_json_prewarm_handle,
        )?
    } else {
        execute_shared_reference_run(
            targets,
            options.reference_dir.as_deref(),
            db_path,
            csv_path,
            &prewarmed_outputs,
            &mut preloaded_table_indices,
            rte_seg_prewarm_handle,
            airway_reference_json_prewarm_handle,
        )?
    };

    print_output_reports(&output_results, total_start.elapsed());
    Ok(output_results)
}

fn execute_multi_output_run(
    targets: &[OutputLocation],
    db_path: &Path,
    rte_seg_path: &Path,
    prewarmed_outputs: &HashMap<PathBuf, OutputPrewarmResult>,
    preloaded_table_indices: &mut HashMap<PathBuf, PreloadedTableIndicesByName>,
    rte_seg_prewarm_handle: thread::JoinHandle<Result<PreloadedRteSegData>>,
    airway_reference_json_prewarm_handle: thread::JoinHandle<
        Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>>,
    >,
) -> Result<Vec<OutputExecutionResult>> {
    let (catalog, preloaded_rte_seg, mut preloaded_reference_jsons) =
        thread::scope(|scope| -> Result<_> {
            let catalog_handle = scope.spawn(|| DfdCatalog::load(db_path));
            let preloaded_rte_seg = join_rte_seg_prewarm(rte_seg_prewarm_handle)?;
            let preloaded_reference_jsons =
                join_airway_reference_json_prewarm(airway_reference_json_prewarm_handle)?;
            let catalog = match catalog_handle.join() {
                Ok(result) => result?,
                Err(payload) => std::panic::resume_unwind(payload),
            };
            Ok((catalog, preloaded_rte_seg, preloaded_reference_jsons))
        })?;
    let preloaded_waypoint_candidates = preload_waypoint_candidates(&catalog, &preloaded_rte_seg);
    let per_target_inputs = targets
        .iter()
        .cloned()
        .map(|output| {
            let preloaded_reference_json = take_preloaded_airway_reference_json(
                &mut preloaded_reference_jsons,
                Some(output.path.as_path()),
            );
            let preloaded_existing_indices =
                take_preloaded_table_indices(preloaded_table_indices, output.path.as_path());
            (output, preloaded_reference_json, preloaded_existing_indices)
        })
        .collect::<Vec<_>>();

    per_target_inputs
        .into_par_iter()
        .map(
            |(output, preloaded_reference_json, preloaded_existing_indices)| {
                let prewarmed = prewarmed_outputs.get(&output.path);
                execute_output_target(ExecuteOutputTargetParams {
                    output,
                    prewarmed,
                    catalog: &catalog,
                    rte_seg_path,
                    preloaded_rte_seg: &preloaded_rte_seg,
                    preloaded_waypoint_candidates: &preloaded_waypoint_candidates,
                    preloaded_reference_json,
                    preloaded_existing_indices,
                    reference_source: AirwayReferenceSource::PerTarget,
                })
            },
        )
        .collect::<Vec<_>>()
        .into_iter()
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn execute_shared_reference_run(
    targets: &[OutputLocation],
    explicit_reference_dir: Option<&Path>,
    db_path: &Path,
    rte_seg_path: &Path,
    prewarmed_outputs: &HashMap<PathBuf, OutputPrewarmResult>,
    preloaded_table_indices: &mut HashMap<PathBuf, PreloadedTableIndicesByName>,
    rte_seg_prewarm_handle: thread::JoinHandle<Result<PreloadedRteSegData>>,
    airway_reference_json_prewarm_handle: thread::JoinHandle<
        Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>>,
    >,
) -> Result<Vec<OutputExecutionResult>> {
    let effective_reference_dir =
        explicit_reference_dir.map_or_else(|| targets[0].path.clone(), Path::to_path_buf);

    let (catalog, shared_reference, preloaded_rte_seg) = thread::scope(|scope| -> Result<_> {
        let catalog_handle = scope.spawn(|| DfdCatalog::load(db_path));
        let preloaded_rte_seg = join_rte_seg_prewarm(rte_seg_prewarm_handle)?;
        let mut preloaded_reference_jsons =
            join_airway_reference_json_prewarm(airway_reference_json_prewarm_handle)?;
        let shared_reference = prepare_and_load_shared_airway_reference(
            Some(effective_reference_dir.as_path()),
            rte_seg_path,
            &preloaded_rte_seg,
            take_preloaded_airway_reference_json(
                &mut preloaded_reference_jsons,
                Some(effective_reference_dir.as_path()),
            ),
        )?;
        let catalog = match catalog_handle.join() {
            Ok(result) => result?,
            Err(payload) => std::panic::resume_unwind(payload),
        };
        Ok((catalog, shared_reference, preloaded_rte_seg))
    })?;
    let preloaded_waypoint_candidates = preload_waypoint_candidates(&catalog, &preloaded_rte_seg);

    let shared_indices =
        take_preloaded_table_indices(preloaded_table_indices, &effective_reference_dir);

    if targets.len() == 1 {
        return Ok(vec![execute_output_target(ExecuteOutputTargetParams {
            output: targets[0].clone(),
            prewarmed: prewarmed_outputs.get(&targets[0].path),
            catalog: &catalog,
            rte_seg_path,
            preloaded_rte_seg: &preloaded_rte_seg,
            preloaded_waypoint_candidates: &preloaded_waypoint_candidates,
            preloaded_reference_json: None,
            preloaded_existing_indices: shared_indices,
            reference_source: AirwayReferenceSource::Shared {
                base_json_dir: shared_reference.runtime_reference_dir.as_deref(),
                airway_reference: &shared_reference.airway_reference,
            },
        })?]);
    }

    targets
        .par_iter()
        .cloned()
        .map(|output| {
            let prewarmed = prewarmed_outputs.get(&output.path);
            execute_output_target(ExecuteOutputTargetParams {
                output,
                prewarmed,
                catalog: &catalog,
                rte_seg_path,
                preloaded_rte_seg: &preloaded_rte_seg,
                preloaded_waypoint_candidates: &preloaded_waypoint_candidates,
                preloaded_reference_json: None,
                preloaded_existing_indices: shared_indices.clone(),
                reference_source: AirwayReferenceSource::Shared {
                    base_json_dir: shared_reference.runtime_reference_dir.as_deref(),
                    airway_reference: &shared_reference.airway_reference,
                },
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .collect()
}

pub fn print_output_reports(output_results: &[OutputExecutionResult], total_elapsed: Duration) {
    for result in output_results {
        println!(
            "Updated {} ({})",
            result.output.label,
            result.output.path.display()
        );
        print_export_stats(&result.export_stats);
    }

    println!("Total elapsed: {}", format_duration(total_elapsed));
}

fn print_export_stats(stats: &ExportStats) {
    println!(
        "  Waypoint index: {} rows in {}",
        stats.waypoint_count,
        format_duration(stats.waypoint_index_wall)
    );

    let mut summed_table_phase = PhaseDurations::default();
    for table in &stats.table_stats {
        summed_table_phase.add_assign(&table.phase);
    }
    println!(
        "  Table batch: {} tables in {} (db {}, transform {}, write {}, summed {})",
        stats.table_stats.len(),
        format_duration(stats.table_export_wall),
        format_duration(summed_table_phase.db_read),
        format_duration(summed_table_phase.json_transform),
        format_duration(summed_table_phase.json_write),
        format_duration(summed_table_phase.total())
    );
    for table in &stats.table_stats {
        print_table_export_stats(table);
    }

    let terminal_legs = &stats.terminal_leg_stats;
    println!(
        "  Terminal legs: {} rows, {} files in {} (phase total {}, db {}, transform {}, write {}, legs {}, metadata {}, runway {}, waypoint {}, group {}, cleanup {})",
        terminal_legs.row_count,
        terminal_legs.file_count,
        format_duration(stats.terminal_leg_wall),
        format_duration(terminal_legs.phase.total()),
        format_duration(terminal_legs.phase.db_read),
        format_duration(terminal_legs.phase.json_transform),
        format_duration(terminal_legs.phase.json_write),
        format_duration(terminal_legs.detail.db_terminal_legs),
        format_duration(terminal_legs.detail.db_terminal_metadata),
        format_duration(terminal_legs.detail.db_runway_coords),
        format_duration(terminal_legs.detail.db_waypoint_coords),
        format_duration(terminal_legs.detail.group_rows),
        format_duration(terminal_legs.detail.cleanup_files)
    );

    println!(
        "  Airways: waypoint candidates {}, build {}, merge {}, write airways {}, write legs {}",
        format_duration(stats.airway_detail.waypoint_candidates_load),
        format_duration(stats.airway_detail.build_from_rte_seg),
        format_duration(stats.airway_detail.merge_outputs),
        format_duration(stats.airway_detail.write_airways),
        format_duration(stats.airway_detail.write_airway_legs)
    );
    println!("  Output total: {}", format_duration(stats.total_elapsed));
}

fn print_table_export_stats(table: &TableExportStats) {
    println!(
        "    {}: {} rows (phase total {}, db {}, transform {}, write {})",
        table.table_name,
        table.row_count,
        format_duration(table.phase.total()),
        format_duration(table.phase.db_read),
        format_duration(table.phase.json_transform),
        format_duration(table.phase.json_write)
    );

    if let Some(detail) = &table.detail {
        println!(
            "      source {}, formatted {}, existing {}, format {}, merge {}",
            detail.source_rows,
            detail.formatted_rows,
            format_duration(detail.existing_load),
            format_duration(detail.format_rows),
            format_duration(detail.merge_rows)
        );
    }
}

fn start_output_prewarm(
    targets: &[OutputLocation],
    start_terminal_id: Option<i64>,
) -> thread::JoinHandle<Result<HashMap<PathBuf, OutputPrewarmResult>>> {
    let output_targets = targets.to_vec();

    thread::spawn(move || prewarm_output_targets(&output_targets, start_terminal_id))
}

fn join_output_prewarm(
    handle: thread::JoinHandle<Result<HashMap<PathBuf, OutputPrewarmResult>>>,
) -> Result<HashMap<PathBuf, OutputPrewarmResult>> {
    match handle.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn start_airway_reference_json_prewarm(
    targets: &[OutputLocation],
    explicit_reference_dir: Option<&Path>,
) -> thread::JoinHandle<Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>>> {
    let mut reference_dirs = Vec::new();
    let mut seen_dirs = HashSet::new();

    if let Some(ref_dir) = explicit_reference_dir {
        let owned = ref_dir.to_path_buf();
        if seen_dirs.insert(owned.clone()) {
            reference_dirs.push(owned);
        }
    } else {
        for output in targets {
            if seen_dirs.insert(output.path.clone()) {
                reference_dirs.push(output.path.clone());
            }
        }
    }

    thread::spawn(move || prewarm_airway_reference_jsons(&reference_dirs))
}

fn join_airway_reference_json_prewarm(
    handle: thread::JoinHandle<Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>>>,
) -> Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>> {
    match handle.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn start_table_index_prewarm(
    targets: &[OutputLocation],
    explicit_reference_dir: Option<&Path>,
) -> thread::JoinHandle<Result<HashMap<PathBuf, PreloadedTableIndicesByName>>> {
    let mut lookup_dirs = Vec::new();
    let mut seen_dirs = HashSet::new();

    if let Some(ref_dir) = explicit_reference_dir {
        let owned = ref_dir.to_path_buf();
        if seen_dirs.insert(owned.clone()) {
            lookup_dirs.push(owned);
        }
    } else {
        for output in targets {
            if seen_dirs.insert(output.path.clone()) {
                lookup_dirs.push(output.path.clone());
            }
        }
    }

    thread::spawn(move || prewarm_table_indices(&lookup_dirs))
}

fn join_table_index_prewarm(
    handle: thread::JoinHandle<Result<HashMap<PathBuf, PreloadedTableIndicesByName>>>,
) -> Result<HashMap<PathBuf, PreloadedTableIndicesByName>> {
    match handle.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn start_rte_seg_prewarm(rte_seg_path: PathBuf) -> thread::JoinHandle<Result<PreloadedRteSegData>> {
    thread::spawn(move || airways::preload_rte_seg(rte_seg_path.as_path()))
}

fn join_rte_seg_prewarm(
    handle: thread::JoinHandle<Result<PreloadedRteSegData>>,
) -> Result<PreloadedRteSegData> {
    match handle.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn prewarm_output_targets(
    output_targets: &[OutputLocation],
    start_terminal_id: Option<i64>,
) -> Result<HashMap<PathBuf, OutputPrewarmResult>> {
    let prewarm_one = |output: &OutputLocation| -> Result<(PathBuf, OutputPrewarmResult)> {
        prepare_output_directory(&output.path)?;

        let start_terminal_id = match start_terminal_id {
            Some(value) => Some(value),
            None => Some(detect_start_terminal_id(&output.path)?),
        };

        Ok((
            output.path.clone(),
            OutputPrewarmResult { start_terminal_id },
        ))
    };

    let prewarmed = if output_targets.len() > 1 {
        output_targets
            .par_iter()
            .map(prewarm_one)
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<Vec<_>>>()?
    } else {
        output_targets
            .iter()
            .map(prewarm_one)
            .collect::<Result<Vec<_>>>()?
    };

    Ok(prewarmed.into_iter().collect())
}

fn prewarm_airway_reference_jsons(
    reference_dirs: &[PathBuf],
) -> Result<HashMap<PathBuf, PreloadedAirwayReferenceJson>> {
    let prewarm_one = |reference_dir: &PathBuf| -> Result<(PathBuf, PreloadedAirwayReferenceJson)> {
        let preloaded =
            preload_airway_reference_json(Some(reference_dir.as_path()))?.unwrap_or_default();
        Ok((reference_dir.clone(), preloaded))
    };

    let prewarmed = if reference_dirs.len() > 1 {
        reference_dirs
            .par_iter()
            .map(prewarm_one)
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<Vec<_>>>()?
    } else {
        reference_dirs
            .iter()
            .map(prewarm_one)
            .collect::<Result<Vec<_>>>()?
    };

    Ok(prewarmed.into_iter().collect())
}

fn prewarm_table_indices(
    output_paths: &[PathBuf],
) -> Result<HashMap<PathBuf, PreloadedTableIndicesByName>> {
    let prewarm_one = |output_path: &PathBuf| {
        let indices = preload_existing_table_indices(Some(output_path.as_path()), EXPORT_TABLES)?;
        Ok::<_, anyhow::Error>((output_path.clone(), indices))
    };

    let prewarmed = if output_paths.len() > 1 {
        output_paths
            .par_iter()
            .map(prewarm_one)
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<Vec<_>>>()?
    } else {
        output_paths
            .iter()
            .map(prewarm_one)
            .collect::<Result<Vec<_>>>()?
    };

    Ok(prewarmed.into_iter().collect())
}

fn take_preloaded_airway_reference_json(
    preloaded_reference_jsons: &mut HashMap<PathBuf, PreloadedAirwayReferenceJson>,
    reference_dir: Option<&Path>,
) -> Option<PreloadedAirwayReferenceJson> {
    reference_dir.and_then(|path| preloaded_reference_jsons.remove(path))
}

fn take_preloaded_table_indices(
    preloaded_table_indices: &mut HashMap<PathBuf, PreloadedTableIndicesByName>,
    lookup_dir: &Path,
) -> Option<PreloadedTableIndicesByName> {
    preloaded_table_indices.remove(lookup_dir)
}

fn prepare_and_load_shared_airway_reference(
    runtime_reference_dir: Option<&Path>,
    rte_seg_path: &Path,
    preloaded_rte_seg: &PreloadedRteSegData,
    preloaded_reference_json: Option<PreloadedAirwayReferenceJson>,
) -> Result<SharedAirwayReferenceContext> {
    let (airway_reference, _) = load_airway_reference(
        runtime_reference_dir,
        rte_seg_path,
        Some(preloaded_rte_seg),
        preloaded_reference_json,
    )?;

    Ok(SharedAirwayReferenceContext {
        runtime_reference_dir: runtime_reference_dir.map(Path::to_path_buf),
        airway_reference,
    })
}

fn execute_output_target(params: ExecuteOutputTargetParams<'_>) -> Result<OutputExecutionResult> {
    let ExecuteOutputTargetParams {
        output,
        prewarmed,
        catalog,
        rte_seg_path,
        preloaded_rte_seg,
        preloaded_waypoint_candidates,
        preloaded_reference_json,
        preloaded_existing_indices,
        reference_source,
    } = params;

    let start_terminal_id = if let Some(prewarmed) = prewarmed {
        match prewarmed.start_terminal_id {
            Some(start_terminal_id) => start_terminal_id,
            None => detect_start_terminal_id(&output.path)?,
        }
    } else {
        detect_start_terminal_id(&output.path)?
    };

    let (base_json_dir, airway_reference) = match reference_source {
        AirwayReferenceSource::Shared {
            base_json_dir,
            airway_reference,
        } => (base_json_dir, airway_reference),
        AirwayReferenceSource::PerTarget => {
            let (airway_reference, _) = load_airway_reference(
                Some(&output.path),
                rte_seg_path,
                Some(preloaded_rte_seg),
                preloaded_reference_json,
            )?;
            let export_stats = export_db3_to_json(ExportDb3ToJsonParams {
                catalog,
                start_terminal_id,
                output_dir: &output.path,
                base_json_dir: Some(&output.path),
                airway_reference: &airway_reference,
                rte_seg_path,
                preloaded_rte_seg,
                preloaded_waypoint_candidates,
                preloaded_existing_indices,
            })?;
            return Ok(OutputExecutionResult {
                output,
                export_stats,
            });
        }
    };

    let export_stats = export_db3_to_json(ExportDb3ToJsonParams {
        catalog,
        start_terminal_id,
        output_dir: &output.path,
        base_json_dir,
        airway_reference,
        rte_seg_path,
        preloaded_rte_seg,
        preloaded_waypoint_candidates,
        preloaded_existing_indices,
    })?;

    Ok(OutputExecutionResult {
        output,
        export_stats,
    })
}

struct TerminalExportContext {
    resolved_terminals: ResolvedTerminals,
    existing_rows: Mutex<Vec<Map<String, Value>>>,
    existing_load_time: Duration,
    extra_excluded_existing_terminals: bool,
    existing_runway_ids: FxHashSet<i64>,
}

fn export_db3_to_json(params: ExportDb3ToJsonParams<'_>) -> Result<ExportStats> {
    let export_start = Instant::now();
    let waypoint_index_start = Instant::now();
    let has_preloaded_indices = params.preloaded_existing_indices.is_some();
    let (context, preloaded_existing_indices) = params.split();
    let indices = build_reference_id_indices(context.catalog, context.base_json_dir)?;
    let waypoint_read_time = waypoint_index_start.elapsed();
    let waypoint_count = indices.waypoint_count();

    let existing_load_start = Instant::now();
    let existing_terminal_rows = load_existing_json_rows(context.base_json_dir, "Terminals.json")?;
    let existing_load_time = existing_load_start.elapsed();
    let resolved_terminals = context
        .catalog
        .resolve_terminals(&existing_terminal_rows, context.start_terminal_id);
    let extra_excluded_existing_terminals = if context.base_json_dir == Some(context.output_dir) {
        false
    } else {
        load_existing_json_rows(Some(context.output_dir), "Terminals.json")?
            .iter()
            .any(is_excluded_terminal_row)
    };
    let existing_runway_ids = if context.base_json_dir.is_none() {
        FxHashSet::default()
    } else if has_preloaded_indices {
        preloaded_existing_indices
            .get("Runways")
            .map_or_else(FxHashSet::default, |existing| existing.ids.clone())
    } else {
        load_existing_id_index(context.base_json_dir, "Runways")?
            .map_or_else(FxHashSet::default, |existing| existing.ids)
    };
    let terminal_ctx = TerminalExportContext {
        resolved_terminals,
        existing_rows: Mutex::new(existing_terminal_rows),
        existing_load_time,
        extra_excluded_existing_terminals,
        existing_runway_ids,
    };

    let table_jobs = build_table_jobs(preloaded_existing_indices);
    let export_results = export_related_outputs(&context, &indices, &terminal_ctx, table_jobs)?;

    Ok(ExportStats {
        waypoint_count,
        waypoint_index_wall: waypoint_read_time,
        table_stats: export_results.table_stats,
        table_export_wall: export_results.table_export_wall,
        airway_detail: export_results.airway_detail,
        terminal_leg_stats: export_results.terminal_leg_stats,
        terminal_leg_wall: export_results.terminal_leg_wall,
        total_elapsed: export_start.elapsed(),
    })
}

fn build_reference_id_indices(
    catalog: &DfdCatalog,
    base_json_dir: Option<&Path>,
) -> Result<ReferenceIdIndices> {
    let (airport_chain_result, waypoint_and_navaid_result) = rayon::join(
        || {
            let airport = build_airport_id_index(catalog, base_json_dir)?;
            let runway = build_runway_id_index(catalog, base_json_dir, &airport)?;
            let ils = build_ils_id_index(catalog, base_json_dir, &runway)?;
            Ok::<_, anyhow::Error>((airport, runway, ils))
        },
        || {
            let (waypoint, navaid) = rayon::join(
                || build_waypoint_id_index(catalog, base_json_dir),
                || build_navaid_id_index(catalog, base_json_dir),
            );
            Ok::<_, anyhow::Error>((waypoint?, navaid?))
        },
    );
    let (airport, runway, ils) = airport_chain_result?;
    let (waypoint, navaid) = waypoint_and_navaid_result?;

    Ok(ReferenceIdIndices {
        airport,
        runway,
        ils,
        waypoint,
        navaid,
    })
}

fn build_table_jobs(
    mut preloaded_existing_indices: PreloadedTableIndicesByName,
) -> Vec<(&'static str, Option<ExistingJsonIndex>)> {
    EXPORT_TABLES
        .iter()
        .map(|table_name| (*table_name, preloaded_existing_indices.remove(*table_name)))
        .collect()
}

fn export_related_outputs(
    context: &ExportRuntimeContext<'_>,
    indices: &ReferenceIdIndices,
    terminal_ctx: &TerminalExportContext,
    table_jobs: Vec<(&'static str, Option<ExistingJsonIndex>)>,
) -> Result<RelatedExportResults> {
    let ((table_export_result, airway_export_result), terminal_legs_result) = rayon::join(
        || {
            rayon::join(
                || export_table_batch(context, indices, terminal_ctx, table_jobs),
                || {
                    export_airway_tables(
                        context.catalog,
                        context.output_dir,
                        context.airway_reference,
                        context.rte_seg_path,
                        Some(context.preloaded_rte_seg),
                        Some(context.preloaded_waypoint_candidates),
                        Some(&indices.waypoint),
                    )
                },
            )
        },
        || {
            let terminal_leg_start = Instant::now();
            export_terminal_legs(TerminalLegExportParams {
                catalog: context.catalog,
                resolved_terminals: &terminal_ctx.resolved_terminals,
                extra_excluded_existing_terminals: terminal_ctx.extra_excluded_existing_terminals,
                start_terminal_id: context.start_terminal_id,
                output_dir: context.output_dir,
                waypoint_id_index: &indices.waypoint,
                navaid_id_index: &indices.navaid,
            })
            .map(|stats| (stats, terminal_leg_start.elapsed()))
        },
    );

    let (mut table_stats, table_export_wall) = table_export_result?;
    let (airway_stats, airway_detail) = airway_export_result?;
    table_stats.extend(airway_stats);
    let (terminal_leg_stats, terminal_leg_wall) = terminal_legs_result?;
    table_stats.sort_by(|left, right| left.table_name.cmp(&right.table_name));

    Ok(RelatedExportResults {
        table_stats,
        table_export_wall,
        airway_detail,
        terminal_leg_stats,
        terminal_leg_wall,
    })
}

fn export_table_batch(
    context: &ExportRuntimeContext<'_>,
    indices: &ReferenceIdIndices,
    terminal_ctx: &TerminalExportContext,
    table_jobs: Vec<(&'static str, Option<ExistingJsonIndex>)>,
) -> Result<(Vec<TableExportStats>, Duration)> {
    let table_export_start = Instant::now();
    table_jobs
        .into_par_iter()
        .map(|(table_name, preloaded_existing_index)| {
            export_table_job(
                context,
                indices,
                terminal_ctx,
                table_name,
                preloaded_existing_index,
            )
        })
        .collect::<Result<Vec<_>>>()
        .map(|stats| (stats, table_export_start.elapsed()))
}

fn export_table_job(
    context: &ExportRuntimeContext<'_>,
    indices: &ReferenceIdIndices,
    terminal_ctx: &TerminalExportContext,
    table_name: &'static str,
    preloaded_existing_index: Option<ExistingJsonIndex>,
) -> Result<TableExportStats> {
    match table_name {
        "Airports" => export_airports_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.airport,
            preloaded_existing_index,
        ),
        "AirportLookup" => export_airport_lookup_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.airport,
            preloaded_existing_index,
        ),
        "Runways" => export_runways_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.runway,
            &indices.airport,
            preloaded_existing_index,
        ),
        "Ilses" => export_ilses_table(IlsesExportParams {
            catalog: context.catalog,
            output_dir: context.output_dir,
            base_json_dir: context.base_json_dir,
            ils_id_index: &indices.ils,
            runway_id_index: &indices.runway,
            existing_runway_ids: &terminal_ctx.existing_runway_ids,
            preloaded_existing_index,
        }),
        "Waypoints" => export_waypoints_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.waypoint,
            &indices.navaid,
            preloaded_existing_index,
        ),
        "WaypointLookup" => export_waypoint_lookup_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.waypoint,
            preloaded_existing_index,
        ),
        "Navaids" => export_navaids_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.navaid,
            preloaded_existing_index,
        ),
        "NavaidLookup" => export_navaid_lookup_table(
            context.catalog,
            context.output_dir,
            context.base_json_dir,
            &indices.navaid,
            preloaded_existing_index,
        ),
        "Terminals" => {
            let _ = preloaded_existing_index;
            let existing_rows = {
                let mut guard = terminal_ctx
                    .existing_rows
                    .lock()
                    .expect("terminal existing rows lock poisoned");
                std::mem::take(&mut *guard)
            };
            export_terminals_table(TerminalsExportParams {
                resolved_terminals: &terminal_ctx.resolved_terminals,
                existing_rows,
                existing_load_time: terminal_ctx.existing_load_time,
                output_dir: context.output_dir,
                airport_id_index: &indices.airport,
                runway_id_index: &indices.runway,
            })
        }
        _ => bail!("unexpected TFDi export table: {table_name}"),
    }
}

fn format_duration(duration: Duration) -> String {
    if duration.as_secs() >= 60 {
        return format!("{:.2}m", duration.as_secs_f64() / 60.0);
    }
    if duration.as_secs() >= 1 {
        return format!("{:.3}s", duration.as_secs_f64());
    }
    format!("{}ms", duration.as_millis())
}
