use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct PhaseDurations {
    pub db_read: Duration,
    pub json_transform: Duration,
    pub json_write: Duration,
}

impl PhaseDurations {
    pub fn total(&self) -> Duration {
        self.db_read + self.json_transform + self.json_write
    }

    pub fn add_assign(&mut self, other: &Self) {
        self.db_read += other.db_read;
        self.json_transform += other.json_transform;
        self.json_write += other.json_write;
    }
}

#[derive(Clone, Debug)]
pub struct TableExportStats {
    pub table_name: String,
    pub row_count: usize,
    pub phase: PhaseDurations,
    pub detail: Option<TableTimingBreakdown>,
}

#[derive(Clone, Debug, Default)]
pub struct TableTimingBreakdown {
    pub source_rows: usize,
    pub formatted_rows: usize,
    pub existing_load: Duration,
    pub format_rows: Duration,
    pub merge_rows: Duration,
}

#[derive(Clone, Debug)]
pub struct TerminalLegExportStats {
    pub row_count: usize,
    pub file_count: usize,
    pub phase: PhaseDurations,
    pub detail: TerminalLegTimingBreakdown,
}

#[derive(Clone, Debug, Default)]
pub struct TerminalLegTimingBreakdown {
    pub db_terminal_legs: Duration,
    pub db_terminal_metadata: Duration,
    pub db_runway_coords: Duration,
    pub db_waypoint_coords: Duration,
    pub group_rows: Duration,
    pub cleanup_files: Duration,
}

#[derive(Clone, Debug)]
pub struct ExportStats {
    pub waypoint_count: usize,
    pub waypoint_index_wall: Duration,
    pub table_stats: Vec<TableExportStats>,
    pub table_export_wall: Duration,
    pub airway_detail: AirwayTimingBreakdown,
    pub terminal_leg_stats: TerminalLegExportStats,
    pub terminal_leg_wall: Duration,
    pub total_elapsed: Duration,
}

#[derive(Clone, Debug, Default)]
pub struct AirwayTimingBreakdown {
    pub waypoint_candidates_load: Duration,
    pub build_from_rte_seg: Duration,
    pub merge_outputs: Duration,
    pub write_airways: Duration,
    pub write_airway_legs: Duration,
}
