use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde_json::Value;

use fenix_ndb_converter::ifly::{self, IflyOptions, NavdataTarget};
use fenix_ndb_converter::shared::db;
use fenix_ndb_converter::tfdi::{self, TfdiOptions, config::OutputLocation};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp test workspace");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_synthetic_fenix_db(db_path: &Path) {
    let conn = Connection::open(db_path).expect("create synthetic fenix s3db");
    conn.execute_batch(
        r#"
        CREATE TABLE tbl_hdr_header (
            creator VarChar(16) NOT NULL,
            cycle VarChar(4) NOT NULL,
            data_provider VarChar(16) NOT NULL,
            dataset_version VarChar(16) NOT NULL,
            dataset VarChar(20) NOT NULL,
            effective_fromto VarChar(10) NOT NULL,
            parsed_at VarChar(22) NOT NULL,
            revision VarChar(3) NOT NULL
        );

        CREATE TABLE tbl_pa_airports (
            airport_identifier VarChar(4) NOT NULL,
            airport_name VarChar(30) NOT NULL,
            airport_ref_latitude Float NOT NULL,
            airport_ref_longitude Float NOT NULL,
            airport_type VarChar(1) NOT NULL,
            area_code VarChar(3) NOT NULL,
            ata_iata_code VarChar(3) DEFAULT NULL,
            city VarChar(24) DEFAULT NULL,
            continent VarChar(40) DEFAULT NULL,
            country_3letter VarChar(3) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            elevation Int DEFAULT NULL,
            fuel VarChar(14) DEFAULT NULL,
            icao_code VarChar(2) NOT NULL,
            ifr_capability VarChar(1) DEFAULT NULL,
            longest_runway_surface_code VarChar(1) NOT NULL,
            magnetic_variation Real DEFAULT NULL,
            speed_limit_altitude VarChar(5) DEFAULT NULL,
            speed_limit SmallInt DEFAULT NULL,
            state_2letter VarChar(2) DEFAULT NULL,
            state VarChar(50) DEFAULT NULL,
            time_zone VarChar(3) DEFAULT NULL,
            transition_altitude Int DEFAULT NULL,
            transition_level Int DEFAULT NULL
        );

        CREATE TABLE tbl_pg_runways (
            airport_identifier VarChar(4) NOT NULL,
            area_code VarChar(3) DEFAULT NULL,
            displaced_threshold_distance SmallInt DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            landing_threshold_elevation Int DEFAULT NULL,
            llz_identifier VarChar(4) DEFAULT NULL,
            llz_mls_gls_category VarChar(1) DEFAULT NULL,
            part_time_lights VarChar(1) DEFAULT NULL,
            runway_gradient Real DEFAULT NULL,
            runway_identifier VarChar(3) NOT NULL,
            runway_latitude Float DEFAULT NULL,
            runway_length Real NOT NULL,
            runway_lights VarChar(1) DEFAULT NULL,
            runway_longitude Float DEFAULT NULL,
            runway_magnetic_bearing Real DEFAULT NULL,
            runway_true_bearing Real DEFAULT NULL,
            runway_width SmallInt NOT NULL,
            surface_code VarChar(3) DEFAULT NULL,
            threshold_crossing_height Int DEFAULT NULL,
            traffic_pattern_altitude Int DEFAULT NULL,
            traffic_pattern VarChar(1) DEFAULT NULL
        );

        CREATE TABLE tbl_pi_localizers_glideslopes (
            airport_identifier VarChar(4) NOT NULL,
            area_code VarChar(3) DEFAULT NULL,
            gs_angle Real DEFAULT NULL,
            gs_beam_width Real DEFAULT NULL,
            gs_elevation Int DEFAULT NULL,
            gs_latitude Float DEFAULT NULL,
            gs_longitude Float DEFAULT NULL,
            gs_position Int DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            ils_mls_gls_category VarChar(1) DEFAULT NULL,
            llz_bearing Real DEFAULT NULL,
            llz_frequency Real DEFAULT NULL,
            llz_identifier VarChar(4) NOT NULL,
            llz_latitude Float DEFAULT NULL,
            llz_longitude Float DEFAULT NULL,
            llz_position_reference VarChar(1) DEFAULT NULL,
            llz_position Int DEFAULT NULL,
            llz_truebearing Real DEFAULT NULL,
            llz_width Real DEFAULT NULL,
            runway_identifier VarChar(3) DEFAULT NULL,
            station_declination Real DEFAULT NULL
        );

        CREATE TABLE tbl_d_vhfnavaids (
            airport_identifier VarChar(4) DEFAULT NULL,
            area_code VarChar(3) NOT NULL,
            continent VarChar(40) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            datum_code VarChar(3) DEFAULT NULL,
            dme_elevation Int DEFAULT NULL,
            dme_ident VarChar(4) DEFAULT NULL,
            dme_latitude Float DEFAULT NULL,
            dme_longitude Float DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            ilsdme_bias Real DEFAULT NULL,
            magnetic_variation Real DEFAULT NULL,
            navaid_class VarChar(5) NOT NULL,
            navaid_frequency Real NOT NULL,
            navaid_identifier VarChar(4) NOT NULL,
            navaid_latitude Float DEFAULT NULL,
            navaid_longitude Float DEFAULT NULL,
            navaid_name VarChar(30) NOT NULL,
            range SmallInt DEFAULT NULL,
            station_declination Real DEFAULT NULL
        );

        CREATE TABLE tbl_db_enroute_ndbnavaids (
            area_code VarChar(3) NOT NULL,
            continent VarChar(40) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            datum_code VarChar(3) DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            magnetic_variation Real DEFAULT NULL,
            navaid_class VarChar(5) NOT NULL,
            navaid_frequency Real NOT NULL,
            navaid_identifier VarChar(4) NOT NULL,
            navaid_latitude Float DEFAULT NULL,
            navaid_longitude Float DEFAULT NULL,
            navaid_name VarChar(30) NOT NULL,
            range SmallInt DEFAULT NULL
        );

        CREATE TABLE tbl_pn_terminal_ndbnavaids (
            airport_identifier VarChar(4) NOT NULL,
            area_code VarChar(3) NOT NULL,
            continent VarChar(40) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            datum_code VarChar(3) DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            magnetic_variation Real DEFAULT NULL,
            navaid_class VarChar(5) NOT NULL,
            navaid_frequency Real NOT NULL,
            navaid_identifier VarChar(4) NOT NULL,
            navaid_latitude Float DEFAULT NULL,
            navaid_longitude Float DEFAULT NULL,
            navaid_name VarChar(30) NOT NULL,
            range SmallInt DEFAULT NULL
        );

        CREATE TABLE tbl_ea_enroute_waypoints (
            area_code VarChar(3) NOT NULL,
            continent VarChar(40) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            datum_code VarChar(3) DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            magnetic_variation Real DEFAULT NULL,
            waypoint_identifier VarChar(5) NOT NULL,
            waypoint_latitude Float NOT NULL,
            waypoint_longitude Float NOT NULL,
            waypoint_name VarChar(25) NOT NULL,
            waypoint_type VarChar(3) NOT NULL,
            waypoint_usage VarChar(2) DEFAULT NULL
        );

        CREATE TABLE tbl_pc_terminal_waypoints (
            area_code VarChar(3) NOT NULL,
            continent VarChar(40) DEFAULT NULL,
            country VarChar(40) DEFAULT NULL,
            datum_code VarChar(3) DEFAULT NULL,
            icao_code VarChar(2) DEFAULT NULL,
            magnetic_variation Real DEFAULT NULL,
            region_code VarChar(4) NOT NULL,
            waypoint_identifier VarChar(5) NOT NULL,
            waypoint_latitude Float NOT NULL,
            waypoint_longitude Float NOT NULL,
            waypoint_name VarChar(25) NOT NULL,
            waypoint_type VarChar(3) NOT NULL
        );

        CREATE TABLE tbl_pd_sids (
            aircraft_category VarChar(1) DEFAULT NULL,
            airport_identifier VarChar(4) NOT NULL,
            altitude_description VarChar(1) DEFAULT NULL,
            altitude1 Int DEFAULT NULL,
            altitude2 Int DEFAULT NULL,
            arc_radius Real DEFAULT NULL,
            area_code VarChar(3) DEFAULT NULL,
            authorization_required VarChar(1) DEFAULT NULL,
            center_waypoint_icao_code VarChar(2) DEFAULT NULL,
            center_waypoint_latitude Float DEFAULT NULL,
            center_waypoint_longitude Float DEFAULT NULL,
            center_waypoint_ref_table VarChar(2) DEFAULT NULL,
            center_waypoint VarChar(5) DEFAULT NULL,
            course_flag VarChar(1) DEFAULT NULL,
            course Real DEFAULT NULL,
            distance_time Real DEFAULT NULL,
            path_termination VarChar(2) NOT NULL,
            procedure_identifier VarChar(6) NOT NULL,
            recommended_navaid_icao_code VarChar(2) DEFAULT NULL,
            recommended_navaid_latitude Float DEFAULT NULL,
            recommended_navaid_longitude Float DEFAULT NULL,
            recommended_navaid_ref_table VarChar(2) DEFAULT NULL,
            recommended_navaid VarChar(4) DEFAULT NULL,
            rho Real DEFAULT NULL,
            rnp Real DEFAULT NULL,
            route_distance_holding_distance_time VarChar(1) DEFAULT NULL,
            route_type VarChar(1) NOT NULL,
            seqno Int NOT NULL,
            speed_limit_description VarChar(1) DEFAULT NULL,
            speed_limit Int DEFAULT NULL,
            theta Real DEFAULT NULL,
            transition_altitude Int DEFAULT NULL,
            transition_identifier VarChar(5) DEFAULT NULL,
            turn_direction VarChar(1) DEFAULT NULL,
            vertical_angle Real DEFAULT NULL,
            waypoint_description_code VarChar(4) DEFAULT NULL,
            waypoint_icao_code VarChar(2) DEFAULT NULL,
            waypoint_identifier VarChar(5) DEFAULT NULL,
            waypoint_latitude Float DEFAULT NULL,
            waypoint_longitude Float DEFAULT NULL,
            waypoint_ref_table VarChar(2) DEFAULT NULL
        );

        CREATE TABLE tbl_pe_stars (
            aircraft_category VarChar(1) DEFAULT NULL,
            airport_identifier VarChar(4) NOT NULL,
            altitude_description VarChar(1) DEFAULT NULL,
            altitude1 Int DEFAULT NULL,
            altitude2 Int DEFAULT NULL,
            arc_radius Real DEFAULT NULL,
            area_code VarChar(3) DEFAULT NULL,
            authorization_required VarChar(1) DEFAULT NULL,
            center_waypoint_icao_code VarChar(2) DEFAULT NULL,
            center_waypoint_latitude Float DEFAULT NULL,
            center_waypoint_longitude Float DEFAULT NULL,
            center_waypoint_ref_table VarChar(2) DEFAULT NULL,
            center_waypoint VarChar(5) DEFAULT NULL,
            course_flag VarChar(1) DEFAULT NULL,
            course Real DEFAULT NULL,
            distance_time Real DEFAULT NULL,
            path_termination VarChar(2) NOT NULL,
            procedure_identifier VarChar(6) NOT NULL,
            recommended_navaid_icao_code VarChar(2) DEFAULT NULL,
            recommended_navaid_latitude Float DEFAULT NULL,
            recommended_navaid_longitude Float DEFAULT NULL,
            recommended_navaid_ref_table VarChar(2) DEFAULT NULL,
            recommended_navaid VarChar(4) DEFAULT NULL,
            rho Real DEFAULT NULL,
            rnp Real DEFAULT NULL,
            route_distance_holding_distance_time VarChar(1) DEFAULT NULL,
            route_type VarChar(1) NOT NULL,
            seqno Int NOT NULL,
            speed_limit_description VarChar(1) DEFAULT NULL,
            speed_limit Int DEFAULT NULL,
            theta Real DEFAULT NULL,
            transition_altitude Int DEFAULT NULL,
            transition_identifier VarChar(5) DEFAULT NULL,
            turn_direction VarChar(1) DEFAULT NULL,
            vertical_angle Real DEFAULT NULL,
            waypoint_description_code VarChar(4) DEFAULT NULL,
            waypoint_icao_code VarChar(2) DEFAULT NULL,
            waypoint_identifier VarChar(5) DEFAULT NULL,
            waypoint_latitude Float DEFAULT NULL,
            waypoint_longitude Float DEFAULT NULL,
            waypoint_ref_table VarChar(2) DEFAULT NULL
        );

        CREATE TABLE tbl_pf_iaps (
            aircraft_category VarChar(1) DEFAULT NULL,
            airport_identifier VarChar(4) NOT NULL,
            altitude_description VarChar(1) DEFAULT NULL,
            altitude1 Int DEFAULT NULL,
            altitude2 Int DEFAULT NULL,
            arc_radius Real DEFAULT NULL,
            area_code VarChar(3) DEFAULT NULL,
            authorization_required VarChar(1) DEFAULT NULL,
            center_waypoint_icao_code VarChar(2) DEFAULT NULL,
            center_waypoint_latitude Float DEFAULT NULL,
            center_waypoint_longitude Float DEFAULT NULL,
            center_waypoint_ref_table VarChar(2) DEFAULT NULL,
            center_waypoint VarChar(5) DEFAULT NULL,
            course_flag VarChar(1) DEFAULT NULL,
            course Real DEFAULT NULL,
            ctl VarChar(1) DEFAULT NULL,
            distance_time Real DEFAULT NULL,
            gnss_fms_indication VarChar(1) DEFAULT NULL,
            lnav_authorized_sbas VarChar(1) DEFAULT NULL,
            lnav_level_service_name VarChar(1) DEFAULT NULL,
            lnav_vnav_authorized_sbas VarChar(1) DEFAULT NULL,
            lnav_vnav_level_service_name VarChar(1) DEFAULT NULL,
            path_termination VarChar(2) NOT NULL,
            procedure_identifier VarChar(6) NOT NULL,
            recommended_navaid_icao_code VarChar(2) DEFAULT NULL,
            recommended_navaid_latitude Float DEFAULT NULL,
            recommended_navaid_longitude Float DEFAULT NULL,
            recommended_navaid_ref_table VarChar(2) DEFAULT NULL,
            recommended_navaid VarChar(4) DEFAULT NULL,
            rho Real DEFAULT NULL,
            rnp Real DEFAULT NULL,
            route_distance_holding_distance_time VarChar(1) DEFAULT NULL,
            route_type VarChar(1) NOT NULL,
            seqno Int NOT NULL,
            speed_limit_description VarChar(1) DEFAULT NULL,
            speed_limit Int DEFAULT NULL,
            theta Real DEFAULT NULL,
            transition_altitude Int DEFAULT NULL,
            transition_identifier VarChar(5) DEFAULT NULL,
            turn_direction VarChar(1) DEFAULT NULL,
            vertical_angle Real DEFAULT NULL,
            waypoint_description_code VarChar(4) DEFAULT NULL,
            waypoint_icao_code VarChar(2) DEFAULT NULL,
            waypoint_identifier VarChar(5) DEFAULT NULL,
            waypoint_latitude Float DEFAULT NULL,
            waypoint_longitude Float DEFAULT NULL,
            waypoint_ref_table VarChar(2) DEFAULT NULL
        );

        CREATE TABLE tbl_as_grid_mora (starting_latitude TEXT);
        CREATE TABLE tbl_ep_holdings (waypoint_identifier TEXT);
        CREATE TABLE tbl_er_enroute_airways (route_identifier TEXT);
        CREATE TABLE tbl_eu_enroute_airway_restriction (route_identifier TEXT);
        CREATE TABLE tbl_ev_enroute_communication (callsign TEXT);
        CREATE TABLE tbl_pb_gates (gate_identifier TEXT);
        CREATE TABLE tbl_pm_localizer_marker (marker_identifier TEXT);
        CREATE TABLE tbl_pp_pathpoint (approach_procedure_ident TEXT);
        CREATE TABLE tbl_ps_airport_msa (msa_center TEXT);
        CREATE TABLE tbl_pt_gls (gls_station_ident TEXT);
        CREATE TABLE tbl_pv_airport_communication (callsign TEXT);
        CREATE TABLE tbl_tc_cruising_tables (cruise_table_identifier TEXT);
        CREATE TABLE tbl_uc_controlled_airspace (airspace_center TEXT);
        CREATE TABLE tbl_uf_fir_uir (fir_uir_identifier TEXT);
        CREATE TABLE tbl_ur_restrictive_airspace (restrictive_airspace_designation TEXT);

        INSERT INTO tbl_hdr_header (
            creator, cycle, data_provider, dataset_version, dataset, effective_fromto, parsed_at, revision
        )
        VALUES ('FenixSim', '2612n1', 'Navigraph', '2612', 'DFDv2', '2612032612', '2026-12-03', '001');

        -- USA base anchor rows (must precede EEU tail rows)
        INSERT INTO tbl_pa_airports (
            airport_identifier, airport_name, airport_ref_latitude, airport_ref_longitude,
            airport_type, area_code, elevation, icao_code, longest_runway_surface_code,
            speed_limit, speed_limit_altitude, transition_altitude, transition_level
        )
        VALUES (
            'KLAX', 'LOS ANGELES INTL', 33.9425, -118.4081,
            'C', 'USA', 128, 'K2', 'H',
            250, '10000', 18000, 18000
        );

        INSERT INTO tbl_pg_runways (
            airport_identifier, area_code, icao_code, landing_threshold_elevation, llz_identifier,
            runway_identifier, runway_latitude, runway_length, runway_longitude,
            runway_true_bearing, runway_width, surface_code, threshold_crossing_height
        )
        VALUES (
            'KLAX', 'USA', 'K2', 128, 'ILAX',
            'RW07L', 33.9400, 12091.0, -118.4100,
            70.0, 150, 'CONC', 50
        );

        INSERT INTO tbl_pi_localizers_glideslopes (
            airport_identifier, area_code, gs_angle, gs_elevation, icao_code,
            ils_mls_gls_category, llz_bearing, llz_frequency, llz_identifier,
            llz_latitude, llz_longitude, runway_identifier
        )
        VALUES (
            'KLAX', 'USA', 3.0, 128, 'K2',
            '1', 70.0, 111.10, 'ILAX',
            33.9450, -118.3900, 'RW07L'
        );

        INSERT INTO tbl_d_vhfnavaids (
            airport_identifier, area_code, dme_elevation, dme_latitude, dme_longitude,
            icao_code, navaid_class, navaid_frequency, navaid_identifier,
            navaid_latitude, navaid_longitude, navaid_name, station_declination
        )
        VALUES (
            NULL, 'USA', 128, 33.9331, -118.4320,
            'K2', 'VDH  ', 113.60, 'LAX',
            33.9331, -118.4320, 'LOS ANGELES VOR', 12.0
        );

        INSERT INTO tbl_db_enroute_ndbnavaids (
            area_code, icao_code, magnetic_variation, navaid_class, navaid_frequency,
            navaid_identifier, navaid_latitude, navaid_longitude, navaid_name
        )
        VALUES (
            'USA', 'K2', 12.0, 'H  H ', 332.0,
            'ZLA', 34.0000, -118.5000, 'BASE USA NDB'
        );

        INSERT INTO tbl_pn_terminal_ndbnavaids (
            airport_identifier, area_code, icao_code, magnetic_variation, navaid_class,
            navaid_frequency, navaid_identifier, navaid_latitude, navaid_longitude, navaid_name
        )
        VALUES (
            'KLAX', 'USA', 'K2', 12.0, 'H  M ', 278.0,
            'TLA', 33.9500, -118.3500, 'LOS ANGELES TERM NDB'
        );

        INSERT INTO tbl_ea_enroute_waypoints (
            area_code, icao_code, waypoint_identifier, waypoint_latitude, waypoint_longitude,
            waypoint_name, waypoint_type
        )
        VALUES (
            'USA', 'K2', 'FIXUS', 34.1000, -118.2000,
            'FIXUS', 'C  '
        );

        INSERT INTO tbl_pc_terminal_waypoints (
            area_code, icao_code, region_code, waypoint_identifier,
            waypoint_latitude, waypoint_longitude, waypoint_name, waypoint_type
        )
        VALUES (
            'USA', 'K2', 'KLAX', 'CTRUS',
            33.9600, -118.3800, 'CTRUS', 'C  '
        );

        INSERT INTO tbl_pd_sids (
            airport_identifier, area_code, path_termination, procedure_identifier,
            route_type, seqno, transition_identifier, waypoint_identifier,
            waypoint_icao_code, waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES (
            'KLAX', 'USA', 'CF', 'SIDUS',
            '4', 10, 'RW07L', 'FIXUS',
            'K2', 34.1000, -118.2000, 'EA'
        );

        INSERT INTO tbl_pe_stars (
            airport_identifier, area_code, path_termination, procedure_identifier,
            route_type, seqno, transition_identifier, waypoint_identifier,
            waypoint_icao_code, waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES (
            'KLAX', 'USA', 'TF', 'STARU',
            '5', 10, 'ALL', 'FIXUS',
            'K2', 34.1000, -118.2000, 'EA'
        );

        INSERT INTO tbl_pf_iaps (
            airport_identifier, area_code, path_termination, procedure_identifier,
            route_type, seqno, transition_identifier, waypoint_identifier,
            waypoint_icao_code, waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES (
            'KLAX', 'USA', 'CF', 'I07L',
            'I', 10, NULL, 'FIXUS',
            'K2', 34.1000, -118.2000, 'EA'
        );

        -- EEU / NAIP tail rows
        INSERT INTO tbl_pa_airports (
            airport_identifier, airport_name, airport_ref_latitude, airport_ref_longitude,
            airport_type, area_code, elevation, icao_code, longest_runway_surface_code,
            speed_limit, speed_limit_altitude, transition_altitude, transition_level
        )
        VALUES (
            'ZBAD', 'BEIJING DAXING INTL', 39.5092, 116.4106,
            'C', 'EEU', 98, 'ZB', 'H',
            250, '10000', 9843, 11811
        );

        INSERT INTO tbl_pg_runways (
            airport_identifier, area_code, icao_code, landing_threshold_elevation, llz_identifier,
            runway_identifier, runway_latitude, runway_length, runway_longitude,
            runway_true_bearing, runway_width, surface_code, threshold_crossing_height
        )
        VALUES
            ('ZBAD', 'EEU', 'ZB', 98, 'IBDX', 'RW01L', 39.5000, 12467.0, 116.4100, 10.0, 197, 'CONC', 50),
            ('ZBAD', 'EEU', 'ZB', 98, NULL,   'RW01R', 39.5010, 12467.0, 116.4200, 10.0, 197, 'CONC', 50);

        INSERT INTO tbl_pi_localizers_glideslopes (
            airport_identifier, area_code, gs_angle, gs_elevation, icao_code,
            ils_mls_gls_category, llz_bearing, llz_frequency, llz_identifier,
            llz_latitude, llz_longitude, runway_identifier
        )
        VALUES (
            'ZBAD', 'EEU', 3.0, 98, 'ZB',
            '3', 10.0, 111.50, 'IBDX',
            39.5200, 116.4120, 'RW01L'
        );

        -- IBDX: DME-only paired with ILS above, NULL navaid_latitude/longitude triggers dme_* fallback
        -- DXG: VOR/DME in tail
        INSERT INTO tbl_d_vhfnavaids (
            airport_identifier, area_code, dme_elevation, dme_latitude, dme_longitude,
            icao_code, navaid_class, navaid_frequency, navaid_identifier,
            navaid_latitude, navaid_longitude, navaid_name, station_declination
        )
        VALUES
            ('ZBAD', 'EEU', 98, 39.5200, 116.4120, 'ZB', ' I U ', 111.50, 'IBDX', NULL,    NULL,     'DAXING ILS DME', -6.5),
            (NULL,   'EEU', 98, 39.5100, 116.4110, 'ZB', 'VDH  ', 114.70, 'DXG',  39.5100, 116.4110, 'DAXING VOR/DME', -6.5);

        INSERT INTO tbl_db_enroute_ndbnavaids (
            area_code, icao_code, magnetic_variation, navaid_class, navaid_frequency,
            navaid_identifier, navaid_latitude, navaid_longitude, navaid_name
        )
        VALUES (
            'EEU', 'ZB', -8.5, 'H  W ', 360.0,
            'YNJ', 42.8800, 129.4500, 'DEXIN YANJI'
        );

        INSERT INTO tbl_pn_terminal_ndbnavaids (
            airport_identifier, area_code, icao_code, magnetic_variation, navaid_class,
            navaid_frequency, navaid_identifier, navaid_latitude, navaid_longitude, navaid_name
        )
        VALUES (
            'ZBAD', 'EEU', 'ZB', -6.5, 'H  H ', 380.0,
            'BDX', 39.4700, 116.4000, 'DAXING LOCATOR'
        );

        INSERT INTO tbl_ea_enroute_waypoints (
            area_code, icao_code, waypoint_identifier, waypoint_latitude, waypoint_longitude,
            waypoint_name, waypoint_type
        )
        VALUES
            ('EEU', 'ZS', 'E2E01', 30.0, 120.0, 'E2E01', 'C  '),
            ('EEU', 'ZS', 'E2E02', 31.0, 121.0, 'E2E02', 'C  ');

        INSERT INTO tbl_pc_terminal_waypoints (
            area_code, icao_code, region_code, waypoint_identifier,
            waypoint_latitude, waypoint_longitude, waypoint_name, waypoint_type
        )
        VALUES (
            'EEU', 'ZB', 'ZBAD', 'ARCTR',
            39.4800, 116.4000, 'ARCTR', 'C  '
        );

        -- SID: RW01B multi-leg expansion + FlyOver (EY  ) + NULL transition -> ALL
        INSERT INTO tbl_pd_sids (
            airport_identifier, altitude_description, altitude1, area_code, course,
            distance_time, path_termination, procedure_identifier, route_type, seqno,
            speed_limit, speed_limit_description, transition_identifier,
            waypoint_description_code, waypoint_icao_code, waypoint_identifier,
            waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES
            ('ZBAD', '+',  3000, 'EEU', 10.0, 5.0,  'CF', 'TEST1A', '4', 10, 230,  '-',  'RW01B', 'EY  ', 'ZS', 'E2E01', 30.0, 120.0, 'EA'),
            ('ZBAD', NULL, NULL, 'EEU', NULL, 10.0, 'TF', 'TEST1A', '4', 20, NULL, NULL, 'RW01B', 'EE  ', 'ZS', 'E2E02', 31.0, 121.0, 'EA'),
            ('ZBAD', ' ',  6000, 'EEU', NULL, 8.0,  'TF', 'TEST1A', '5', 30, NULL, NULL, NULL,    'EE  ', 'ZS', 'E2E02', 31.0, 121.0, 'EA');

        -- STAR: HM holding time 'T' -> 4.0 + RF arc center PC
        INSERT INTO tbl_pe_stars (
            airport_identifier, altitude_description, altitude1, arc_radius, area_code,
            center_waypoint, center_waypoint_icao_code, center_waypoint_latitude,
            center_waypoint_longitude, center_waypoint_ref_table, course, distance_time,
            path_termination, procedure_identifier, route_distance_holding_distance_time,
            route_type, seqno, transition_identifier, turn_direction,
            waypoint_description_code, waypoint_icao_code, waypoint_identifier,
            waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES
            ('ZBAD', '+', 5000, NULL, 'EEU', NULL,    NULL, NULL,    NULL,     NULL, 180.0, 1.0,  'HM', 'ARR1A', 'T',  '5', 10, NULL,    'R',  'E   ', 'ZS', 'E2E02', 31.0, 121.0, 'EA'),
            ('ZBAD', '+', 3000, 5.0,  'EEU', 'ARCTR', 'ZB', 39.4800, 116.4000, 'PC', NULL,  12.0, 'RF', 'ARR1A', NULL, '6', 20, 'RW01L', NULL, 'E   ', 'ZS', 'E2E01', 30.0, 120.0, 'EA');

        -- IAP: PI recommended navaid excluded from NavID, vertical_angle -3.0 -> 3.0, GY M MAP on PG
        INSERT INTO tbl_pf_iaps (
            airport_identifier, altitude_description, altitude1, area_code, course,
            distance_time, path_termination, procedure_identifier,
            recommended_navaid, recommended_navaid_icao_code, recommended_navaid_latitude,
            recommended_navaid_longitude, recommended_navaid_ref_table,
            route_type, seqno, transition_identifier, vertical_angle,
            waypoint_description_code, waypoint_icao_code, waypoint_identifier,
            waypoint_latitude, waypoint_longitude, waypoint_ref_table
        )
        VALUES
            ('ZBAD', '+',  2000, 'EEU', 10.0, 4.0, 'CF', 'I01L', 'IBDX', 'ZB', 39.5200, 116.4120, 'PI', 'I', 10, NULL, -3.0, 'E F ', 'ZB', 'E2E01', 30.0000, 120.0000, 'EA'),
            ('ZBAD', NULL, NULL, 'EEU', 10.0, 4.0, 'CF', 'I01L', 'IBDX', 'ZB', 39.5200, 116.4120, 'PI', 'I', 20, NULL, -3.0, 'GY M', 'ZB', 'RW01L', 39.5000, 116.4100, 'PG');
        "#,
    )
    .expect("seed synthetic fenix s3db");
}

fn create_synthetic_rte_seg_csv(csv_path: &Path) {
    let contents = concat!(
        "TXT_DESIG,CODE_POINT_START,CODE_TYPE_START,GEO_LAT_START_ACCURACY,GEO_LONG_START_ACCURACY,CODE_POINT_END,CODE_TYPE_END,GEO_LAT_END_ACCURACY,GEO_LONG_END_ACCURACY,CODE_DIR\n",
        "Z999,E2E01,DESIGNATED_POINT,N300000.00,E1200000.00,E2E02,DESIGNATED_POINT,N310000.00,E1210000.00,X\n"
    );
    fs::write(csv_path, contents).expect("write synthetic RTE_SEG.csv");
}

fn create_ifly_fixture(navdata_dir: &Path) -> PathBuf {
    let permanent = navdata_dir.join("Permanent");
    fs::create_dir_all(permanent.join("Sid")).expect("create Permanent/Sid");
    fs::create_dir_all(permanent.join("Star")).expect("create Permanent/Star");
    fs::create_dir_all(permanent.join("Supp")).expect("create Permanent/Supp");
    fs::write(permanent.join("cycle.json"), r#"{"cycle":"2612"}"#).expect("write cycle.json");
    fs::write(
        permanent.join("FMC_Ident.txt"),
        "[Ident]\r\nNavData=AIRAC-2612\r\n",
    )
    .expect("write FMC_Ident.txt");
    let route_file = permanent.join("WPNAVRTE.txt");
    fs::write(&route_file, ";Header\r\n").expect("write WPNAVRTE.txt");
    route_file
}

fn read_json_array(path: &Path) -> Vec<Value> {
    let parsed: Value = serde_json::from_str(&fs::read_to_string(path).expect("read json file"))
        .expect("parse json file");
    parsed.as_array().expect("json root is array").clone()
}

fn id_set(rows: &[Value], key: &str) -> HashSet<i64> {
    rows.iter()
        .filter_map(|row| row.get(key).and_then(Value::as_i64))
        .collect()
}

fn collect_procedure_leg_snapshots(procedure_dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(procedure_dir).expect("read ProcedureLegs dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("TermID_") && name.ends_with(".json") {
            files.insert(name, fs::read(entry.path()).expect("read TermID json"));
        }
    }
    files
}

#[test]
fn converts_shared_fenix_db_and_csv_for_both_ifly_and_tfdi() {
    let workspace = TempDirGuard::new("fenix_ndb_unified_e2e");
    let db_path = workspace.path().join("db.s3db");
    let csv_path = workspace.path().join("RTE_SEG.csv");
    let ifly_navdata_dir = workspace.path().join("ifly").join("navdata");
    let tfdi_output_dir = workspace.path().join("tfdi").join("Nav-Primary");

    create_synthetic_fenix_db(&db_path);
    create_synthetic_rte_seg_csv(&csv_path);
    let ifly_route_file = create_ifly_fixture(&ifly_navdata_dir);
    fs::create_dir_all(&tfdi_output_dir).expect("create tfdi output dir");
    fs::write(tfdi_output_dir.join("Airways.json"), "[]").expect("seed Airways.json");
    fs::write(tfdi_output_dir.join("AirwayLegs.json"), "[]").expect("seed AirwayLegs.json");

    // Verify shared DB validation and AIRAC cycle parsing (revision suffix stripped).
    let conn = db::open_fenix_connection(&db_path).expect("open shared fenix s3db");
    assert_eq!(
        db::read_fenix_airac_cycle(&conn).expect("read AIRAC cycle"),
        "2612"
    );
    drop(conn);

    // Run 1: iFly conversion.
    let ifly_targets = vec![NavdataTarget {
        source_label: "集成测试".to_string(),
        route_file: ifly_route_file.clone(),
        navdata_path: ifly_navdata_dir.clone(),
    }];
    let ifly_options = IflyOptions {
        skip_layout_update: true,
        ..Default::default()
    };
    ifly::run(&db_path, &csv_path, &ifly_targets, &ifly_options).expect("iFly Run 1 succeeds");

    let backup_route = ifly_navdata_dir
        .join("Permanent")
        .join("WPNAVRTE.txt.ifly-ndb.bak");
    assert!(backup_route.is_file(), "iFly backup WPNAVRTE should exist");
    let updated_route = fs::read_to_string(&ifly_route_file).expect("read updated WPNAVRTE.txt");
    assert!(
        updated_route.contains("Z999"),
        "updated WPNAVRTE.txt should contain Z999"
    );

    let supplemental_dir = ifly_navdata_dir.join("Supplemental");
    let airports_dat =
        fs::read_to_string(supplemental_dir.join("AIRPORTS.dat")).expect("read AIRPORTS.dat");
    assert!(
        airports_dat.contains("ZBAD"),
        "AIRPORTS.dat should include EEU tail airport ZBAD"
    );
    assert!(
        !airports_dat.contains("KLAX"),
        "AIRPORTS.dat should exclude USA anchor airport KLAX"
    );
    assert!(supplemental_dir.join("WPNAVAPT.txt").is_file());
    assert!(supplemental_dir.join("WPNAVAID.txt").is_file());
    assert!(supplemental_dir.join("WPNAVFIX.txt").is_file());
    let supp_ident =
        fs::read_to_string(supplemental_dir.join("FMC_Ident.txt")).expect("read FMC_Ident.txt");
    assert!(supp_ident.contains("SuppData=NAIP-2612"));

    let zbad_sid_path = supplemental_dir.join("Sid").join("ZBAD.sid");
    let zbad_sid = fs::read_to_string(&zbad_sid_path).expect("read ZBAD.sid");
    assert!(
        zbad_sid.contains("TEST1A.01L") && zbad_sid.contains("TEST1A.01R"),
        "ZBAD.sid should contain expanded RW01B sections TEST1A.01L and TEST1A.01R"
    );
    assert!(supplemental_dir.join("Star").join("ZBAD.star").is_file());
    assert!(supplemental_dir.join("Star").join("ZBAD.app").is_file());

    // Snapshot iFly outputs before Run 2 for byte-level idempotency check.
    let ifly_run1_airports =
        fs::read(supplemental_dir.join("AIRPORTS.dat")).expect("snapshot AIRPORTS.dat");
    let ifly_run1_wpnavapt =
        fs::read(supplemental_dir.join("WPNAVAPT.txt")).expect("snapshot WPNAVAPT.txt");
    let ifly_run1_wpnavaid =
        fs::read(supplemental_dir.join("WPNAVAID.txt")).expect("snapshot WPNAVAID.txt");
    let ifly_run1_wpnavfix =
        fs::read(supplemental_dir.join("WPNAVFIX.txt")).expect("snapshot WPNAVFIX.txt");
    let ifly_run1_wpnavrte = fs::read(&ifly_route_file).expect("snapshot WPNAVRTE.txt");
    let ifly_run1_sid = fs::read(&zbad_sid_path).expect("snapshot ZBAD.sid");

    // Run 2: iFly conversion (idempotency check).
    ifly::run(&db_path, &csv_path, &ifly_targets, &ifly_options).expect("iFly Run 2 succeeds");
    assert_eq!(
        fs::read(supplemental_dir.join("AIRPORTS.dat")).expect("read AIRPORTS.dat run 2"),
        ifly_run1_airports
    );
    assert_eq!(
        fs::read(supplemental_dir.join("WPNAVAPT.txt")).expect("read WPNAVAPT.txt run 2"),
        ifly_run1_wpnavapt
    );
    assert_eq!(
        fs::read(supplemental_dir.join("WPNAVAID.txt")).expect("read WPNAVAID.txt run 2"),
        ifly_run1_wpnavaid
    );
    assert_eq!(
        fs::read(supplemental_dir.join("WPNAVFIX.txt")).expect("read WPNAVFIX.txt run 2"),
        ifly_run1_wpnavfix
    );
    assert_eq!(
        fs::read(&ifly_route_file).expect("read WPNAVRTE.txt run 2"),
        ifly_run1_wpnavrte
    );
    assert_eq!(
        fs::read(&zbad_sid_path).expect("read ZBAD.sid run 2"),
        ifly_run1_sid
    );

    // Run 1: TFDi conversion on the exact same db.s3db and RTE_SEG.csv.
    let tfdi_targets = vec![OutputLocation {
        label: "集成测试".to_string(),
        path: tfdi_output_dir.clone(),
    }];
    let results = tfdi::run(&db_path, &csv_path, &tfdi_targets, &TfdiOptions::default())
        .expect("TFDi Run 1 succeeds");
    assert_eq!(results.len(), 1);

    let tfdi_tables = [
        "Airports.json",
        "AirportLookup.json",
        "Runways.json",
        "Ilses.json",
        "Navaids.json",
        "NavaidLookup.json",
        "Waypoints.json",
        "WaypointLookup.json",
        "Airways.json",
        "AirwayLegs.json",
        "Terminals.json",
    ];

    let mut tables_by_name: HashMap<&str, Vec<Value>> = HashMap::new();
    for file_name in tfdi_tables {
        let path = tfdi_output_dir.join(file_name);
        assert!(path.is_file(), "TFDi output {file_name} should exist");
        tables_by_name.insert(file_name, read_json_array(&path));
    }

    let airports = &tables_by_name["Airports.json"];
    let runways = &tables_by_name["Runways.json"];
    let ilses = &tables_by_name["Ilses.json"];
    let navaids = &tables_by_name["Navaids.json"];
    let waypoints = &tables_by_name["Waypoints.json"];
    let airways = &tables_by_name["Airways.json"];
    let airway_legs = &tables_by_name["AirwayLegs.json"];
    let terminals = &tables_by_name["Terminals.json"];

    assert!(
        airways
            .iter()
            .any(|row| row.get("Ident").and_then(Value::as_str) == Some("Z999")),
        "Airways.json should contain Z999"
    );

    // Verify Ilses: IBDX has packed BCD freq 17911808 and HasDme == 1.
    let ibdx_ils = ilses
        .iter()
        .find(|row| row.get("Ident").and_then(Value::as_str) == Some("IBDX"))
        .expect("Ilses should contain IBDX");
    assert_eq!(ibdx_ils.get("Freq").and_then(Value::as_i64), Some(17911808));
    assert_eq!(ibdx_ils.get("HasDme").and_then(Value::as_i64), Some(1));

    // Verify Navaids: IBDX falls back to dme_latitude/longitude; YNJ maps class 'H  W ' -> Usage 'H' & BCD 0x3600000.
    let ibdx_nav = navaids
        .iter()
        .find(|row| row.get("Ident").and_then(Value::as_str) == Some("IBDX"))
        .expect("Navaids should contain IBDX via dme_* fallback");
    assert_eq!(ibdx_nav.get("Type").and_then(Value::as_i64), Some(8));
    assert_eq!(
        ibdx_nav.get("Latitude").and_then(Value::as_f64),
        Some(39.52)
    );
    assert_eq!(
        ibdx_nav.get("Longitude").and_then(Value::as_f64),
        Some(116.412)
    );

    let ynj_nav = navaids
        .iter()
        .find(|row| row.get("Ident").and_then(Value::as_str) == Some("YNJ"))
        .expect("Navaids should contain YNJ");
    assert_eq!(ynj_nav.get("Type").and_then(Value::as_i64), Some(5));
    assert_eq!(ynj_nav.get("Freq").and_then(Value::as_i64), Some(56623104));
    assert_eq!(ynj_nav.get("Usage").and_then(Value::as_str), Some("H"));

    // Verify Terminals contain only EEU tail procedures (TEST1A, ARR1A, I01L) and not USA anchor procedures.
    assert_eq!(terminals.len(), 3);
    let term_by_name: HashMap<&str, &Value> = terminals
        .iter()
        .map(|row| (row.get("Name").and_then(Value::as_str).unwrap(), row))
        .collect();
    assert!(!term_by_name.contains_key("SIDUS"));
    let i01l = term_by_name["I01L"];
    assert_eq!(
        i01l.get("FullName").and_then(Value::as_str),
        Some("I01L ILS 01L")
    );
    assert_eq!(i01l.get("Rwy").and_then(Value::as_str), Some("01L"));

    // Verify ProcedureLegs/TermID_*.json mappings.
    let proc_dir = tfdi_output_dir.join("ProcedureLegs");
    let test1a_id = term_by_name["TEST1A"]
        .get("ID")
        .and_then(Value::as_i64)
        .unwrap();
    let arr1a_id = term_by_name["ARR1A"]
        .get("ID")
        .and_then(Value::as_i64)
        .unwrap();
    let i01l_id = i01l.get("ID").and_then(Value::as_i64).unwrap();

    // SID TEST1A: RW01B expanded non-interleaved (RW01L, RW01L, RW01R, RW01R, ALL) & FlyOver == -1.
    let test1a_legs = read_json_array(&proc_dir.join(format!("TermID_{test1a_id}.json")));
    let transitions: Vec<&str> = test1a_legs
        .iter()
        .map(|leg| leg.get("Transition").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(transitions, vec!["RW01L", "RW01L", "RW01R", "RW01R", "ALL"]);
    assert_eq!(
        test1a_legs[0].get("IsFlyOver").and_then(Value::as_i64),
        Some(-1)
    );

    // STAR ARR1A: HM holding time 'T' -> Distance 4, RF center ARCTR resolves CenterID/Lat/Lon.
    let arr1a_legs = read_json_array(&proc_dir.join(format!("TermID_{arr1a_id}.json")));
    assert_eq!(
        arr1a_legs[0].get("TrackCode").and_then(Value::as_str),
        Some("HM")
    );
    assert_eq!(
        arr1a_legs[0].get("Distance").and_then(Value::as_i64),
        Some(4)
    );
    assert_eq!(
        arr1a_legs[1].get("TrackCode").and_then(Value::as_str),
        Some("RF")
    );
    assert!(
        arr1a_legs[1]
            .get("CenterID")
            .and_then(Value::as_i64)
            .is_some()
    );
    assert!(
        arr1a_legs[1]
            .get("CenterLat")
            .and_then(Value::as_f64)
            .is_some()
    );
    assert!(
        arr1a_legs[1]
            .get("CenterLon")
            .and_then(Value::as_f64)
            .is_some()
    );

    // IAP I01L: PI excluded from NavID (null), Vnav -3.0 -> 3, PG RW01L GY M -> Alt="MAP" & IsMAP=-1.
    let i01l_legs = read_json_array(&proc_dir.join(format!("TermID_{i01l_id}.json")));
    assert_eq!(i01l_legs.len(), 2);
    assert_eq!(i01l_legs[0].get("NavID"), Some(&Value::Null));
    assert_eq!(i01l_legs[0].get("Vnav").and_then(Value::as_i64), Some(3));
    assert_eq!(i01l_legs[1].get("NavID"), Some(&Value::Null));
    assert_eq!(i01l_legs[1].get("WptID"), Some(&Value::Null));
    assert_eq!(i01l_legs[1].get("Alt").and_then(Value::as_str), Some("MAP"));
    assert_eq!(i01l_legs[1].get("IsMAP").and_then(Value::as_i64), Some(-1));

    // Verify 100% FK closure across TFDi JSON tables and ProcedureLegs.
    let airport_ids = id_set(airports, "ID");
    let runway_ids = id_set(runways, "ID");
    let navaid_ids = id_set(navaids, "ID");
    let waypoint_ids = id_set(waypoints, "ID");
    let airway_ids = id_set(airways, "ID");
    let terminal_ids = id_set(terminals, "ID");

    for row in &tables_by_name["AirportLookup.json"] {
        assert!(airport_ids.contains(&row["ID"].as_i64().unwrap()));
    }
    for row in runways {
        assert!(airport_ids.contains(&row["AirportID"].as_i64().unwrap()));
    }
    for row in ilses {
        assert!(runway_ids.contains(&row["RunwayID"].as_i64().unwrap()));
    }
    for row in &tables_by_name["NavaidLookup.json"] {
        assert!(navaid_ids.contains(&row["ID"].as_i64().unwrap()));
    }
    for row in waypoints {
        if let Some(nav_id) = row.get("NavaidID").and_then(Value::as_i64) {
            assert!(navaid_ids.contains(&nav_id));
        }
    }
    for row in &tables_by_name["WaypointLookup.json"] {
        assert!(waypoint_ids.contains(&row["ID"].as_i64().unwrap()));
    }
    for row in airway_legs {
        assert!(airway_ids.contains(&row["AirwayID"].as_i64().unwrap()));
        assert!(waypoint_ids.contains(&row["Waypoint1ID"].as_i64().unwrap()));
        assert!(waypoint_ids.contains(&row["Waypoint2ID"].as_i64().unwrap()));
    }
    for row in terminals {
        assert!(airport_ids.contains(&row["AirportID"].as_i64().unwrap()));
        if let Some(rwy_id) = row.get("RwyID").and_then(Value::as_i64) {
            assert!(runway_ids.contains(&rwy_id));
        }
    }

    let run1_leg_snapshots = collect_procedure_leg_snapshots(&proc_dir);
    assert_eq!(run1_leg_snapshots.len(), terminal_ids.len());
    for file_name in run1_leg_snapshots.keys() {
        let legs = read_json_array(&proc_dir.join(file_name));
        for leg in legs {
            assert!(terminal_ids.contains(&leg["TerminalID"].as_i64().unwrap()));
            if let Some(wpt_id) = leg.get("WptID").and_then(Value::as_i64) {
                assert!(waypoint_ids.contains(&wpt_id));
            }
            if let Some(nav_id) = leg.get("NavID").and_then(Value::as_i64) {
                assert!(navaid_ids.contains(&nav_id));
            }
            if let Some(center_id) = leg.get("CenterID").and_then(Value::as_i64) {
                assert!(waypoint_ids.contains(&center_id));
            }
        }
    }

    // Snapshot TFDi table row counts before Run 2.
    let run1_counts: HashMap<&str, usize> = tables_by_name
        .iter()
        .map(|(&name, rows)| (name, rows.len()))
        .collect();

    // Run 2: TFDi idempotency check.
    let run2_results = tfdi::run(&db_path, &csv_path, &tfdi_targets, &TfdiOptions::default())
        .expect("TFDi Run 2 succeeds");
    assert_eq!(run2_results.len(), 1);
    for file_name in tfdi_tables {
        let rows = read_json_array(&tfdi_output_dir.join(file_name));
        assert_eq!(
            rows.len(),
            run1_counts[file_name],
            "TFDi Run 2 row count changed for {file_name}"
        );
    }
    let run2_leg_snapshots = collect_procedure_leg_snapshots(&proc_dir);
    assert_eq!(
        run2_leg_snapshots, run1_leg_snapshots,
        "TFDi Run 2 ProcedureLegs filenames and contents should be identical"
    );
}
