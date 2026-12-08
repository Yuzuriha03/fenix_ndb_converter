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
    let conn = Connection::open(db_path).expect("create synthetic fenix db3");
    conn.execute_batch(
        r#"
        CREATE TABLE config (key TEXT, val TEXT);
        CREATE TABLE Airports (
            ID INTEGER PRIMARY KEY,
            Name TEXT,
            ICAO TEXT,
            PrimaryID INTEGER,
            Latitude REAL,
            Longtitude REAL,
            Elevation INTEGER,
            TransitionAltitude INTEGER,
            TransitionLevel INTEGER,
            SpeedLimit INTEGER,
            SpeedLimitAltitude INTEGER
        );
        CREATE TABLE AirportLookup (ID INTEGER PRIMARY KEY, extID TEXT);
        CREATE TABLE Runways (
            ID INTEGER PRIMARY KEY,
            AirportID INTEGER,
            Ident TEXT,
            TrueHeading REAL,
            Length INTEGER,
            Width INTEGER,
            Surface TEXT,
            Latitude REAL,
            Longtitude REAL,
            Elevation INTEGER
        );
        CREATE TABLE ILSes (
            ID INTEGER PRIMARY KEY,
            RunwayID INTEGER,
            Freq INTEGER,
            GsAngle REAL,
            Latitude REAL,
            Longtitude REAL,
            Category INTEGER,
            Ident TEXT,
            LocCourse REAL,
            CrossingHeight INTEGER,
            Elevation INTEGER,
            HasDme INTEGER
        );
        CREATE TABLE Navaids (
            ID INTEGER PRIMARY KEY,
            Ident TEXT,
            Type INTEGER,
            Name TEXT,
            Freq INTEGER,
            Channel TEXT,
            Usage TEXT,
            Latitude REAL,
            Longtitude REAL,
            Elevation INTEGER,
            MagneticVariation REAL,
            Range INTEGER
        );
        CREATE TABLE NavaidLookup (
            ID INTEGER PRIMARY KEY,
            Ident TEXT,
            Type INTEGER,
            Country TEXT,
            NavKeyCode TEXT
        );
        CREATE TABLE Waypoints (
            ID INTEGER PRIMARY KEY,
            Ident TEXT,
            Name TEXT,
            Latitude REAL,
            NavaidID INTEGER,
            Longtitude REAL,
            Collocated INTEGER
        );
        CREATE TABLE WaypointLookup (
            ID INTEGER PRIMARY KEY,
            Ident TEXT,
            Country TEXT
        );
        CREATE TABLE Terminals (
            ID INTEGER PRIMARY KEY,
            AirportID INTEGER,
            Proc INTEGER,
            ICAO TEXT,
            FullName TEXT,
            Name TEXT,
            Rwy TEXT,
            RwyID INTEGER,
            ilsID INTEGER
        );
        CREATE TABLE TerminalLegs (
            ID INTEGER PRIMARY KEY,
            TerminalID INTEGER,
            Type TEXT,
            Transition TEXT,
            TrackCode TEXT,
            WptID INTEGER,
            WptLat REAL,
            WptLon REAL,
            TurnDir TEXT,
            NavID INTEGER,
            NavLat REAL,
            NavLon REAL,
            NavBear REAL,
            NavDist REAL,
            Course REAL,
            Distance REAL,
            Alt TEXT,
            Vnav REAL,
            CenterID INTEGER,
            CenterLat REAL,
            CenterLon REAL
        );
        CREATE TABLE TerminalLegsEx (
            ID INTEGER PRIMARY KEY,
            IsFlyOver INTEGER,
            SpeedLimit INTEGER,
            SpeedLimitDescription TEXT
        );
        CREATE TABLE Airways (ID INTEGER PRIMARY KEY, Ident TEXT);
        CREATE TABLE AirwayLegs (
            ID INTEGER PRIMARY KEY,
            AirwayID INTEGER,
            Level TEXT,
            Waypoint1ID INTEGER,
            Waypoint2ID INTEGER,
            IsStart INTEGER,
            IsEnd INTEGER
        );
        CREATE TABLE AirportCommunication (ID INTEGER PRIMARY KEY);
        CREATE TABLE Gls (ID INTEGER PRIMARY KEY);
        CREATE TABLE GridMora (ID INTEGER PRIMARY KEY);
        CREATE TABLE Holdings (ID INTEGER PRIMARY KEY);
        CREATE TABLE Markers (ID INTEGER PRIMARY KEY);
        CREATE TABLE MarkerTypes (ID INTEGER PRIMARY KEY);
        CREATE TABLE NavaidTypes (ID INTEGER PRIMARY KEY);
        CREATE TABLE SurfaceTypes (ID INTEGER PRIMARY KEY);
        CREATE TABLE TrmLegTypes (ID INTEGER PRIMARY KEY);

        INSERT INTO config (key, val) VALUES ('CycleName', '2607n1');

        INSERT INTO Airports (ID, Name, ICAO, PrimaryID, Latitude, Longtitude, Elevation, TransitionAltitude, TransitionLevel, SpeedLimit, SpeedLimitAltitude)
        VALUES
            (1, 'YANJI CHAOYANGCHUAN', 'ZYYJ', 1, 42.8828, 129.4513, 624, 9843, 11811, 250, 10000),
            (2, 'BEIJING DAXING INTL', 'ZBAD', 2, 39.5092, 116.4106, 98, 9843, 11811, 250, 10000);

        INSERT INTO AirportLookup (ID, extID) VALUES (1, 'ZYYJ'), (2, 'ZBAD');

        INSERT INTO Runways (ID, AirportID, Ident, TrueHeading, Length, Width, Surface, Latitude, Longtitude, Elevation)
        VALUES (1, 2, '01', 10.0, 12467, 197, 'CON', 39.5000, 116.4100, 98);

        INSERT INTO ILSes (ID, RunwayID, Freq, GsAngle, Latitude, Longtitude, Category, Ident, LocCourse, CrossingHeight, Elevation, HasDme)
        VALUES (1, 1, 17911808, 3.0, 39.5200, 116.4120, 3, 'IBDX', 10.0, 50, 98, 1);

        INSERT INTO Navaids (ID, Ident, Type, Name, Freq, Channel, Usage, Latitude, Longtitude, Elevation, MagneticVariation, Range)
        VALUES
            (1, 'YNJ', 2, 'DEXIN YANJI', 11420000, '89X', 'B', 42.8800, 129.4500, 624, -8.5, 100),
            (2, 'DXG', 2, 'DAXING VOR', 11470000, '94X', 'B', 39.5100, 116.4110, 98, -6.5, 130);

        INSERT INTO NavaidLookup (ID, Ident, Type, Country, NavKeyCode)
        VALUES (1, 'YNJ', 2, 'ZB', 'YNJ'), (2, 'DXG', 2, 'ZB', 'DXG');

        INSERT INTO Waypoints (ID, Ident, Name, Latitude, NavaidID, Longtitude, Collocated)
        VALUES
            (1, '89E80', '89E80', 30.0, NULL, 89.0, 0),
            (2, '89E80', '89E80', 30.1, NULL, 89.1, 0),
            (3, 'E2E01', 'E2E01', 30.0, NULL, 120.0, 0),
            (4, 'E2E02', 'E2E02', 31.0, NULL, 121.0, 0);

        INSERT INTO WaypointLookup (ID, Ident, Country)
        VALUES (1, '89E80', 'ZB'), (2, '89E80', 'ZB'), (3, 'E2E01', 'ZS'), (4, 'E2E02', 'ZS');

        INSERT INTO Terminals (ID, AirportID, Proc, ICAO, FullName, Name, Rwy, RwyID, ilsID)
        VALUES
            (1, 1, 1, 'ZYYJ', 'Q09', 'Q09', '09', NULL, NULL),
            (2, 2, 2, 'ZBAD', 'TEST1A', 'TEST1A', '01', 1, 1);

        INSERT INTO TerminalLegs (ID, TerminalID, Type, Transition, TrackCode, WptID, WptLat, WptLon, TurnDir, NavID, NavLat, NavLon, NavBear, NavDist, Course, Distance, Alt, Vnav, CenterID, CenterLat, CenterLon)
        VALUES
            (1, 2, '5', 'RW01', 'TF', 3, 30.0, 120.0, NULL, NULL, NULL, NULL, NULL, NULL, 10.0, 5.0, '3000', NULL, NULL, NULL, NULL);

        INSERT INTO TerminalLegsEx (ID, IsFlyOver, SpeedLimit, SpeedLimitDescription)
        VALUES (1, 0, 230, '-');

        INSERT INTO Airways (ID, Ident) VALUES (1, 'Z999');
        INSERT INTO AirwayLegs (ID, AirwayID, Level, Waypoint1ID, Waypoint2ID, IsStart, IsEnd)
        VALUES (1, 1, 'B', 3, 4, 1, 1);
        "#,
    )
    .expect("seed synthetic fenix db3");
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
    fs::write(permanent.join("cycle.json"), r#"{"cycle":"2607"}"#).expect("write cycle.json");
    fs::write(
        permanent.join("FMC_Ident.txt"),
        "[Ident]\r\nNavData=AIRAC-2607\r\n",
    )
    .expect("write FMC_Ident.txt");
    let route_file = permanent.join("WPNAVRTE.txt");
    fs::write(&route_file, ";Header\r\n").expect("write WPNAVRTE.txt");
    route_file
}

#[test]
fn converts_shared_fenix_db_and_csv_for_both_ifly_and_tfdi() {
    let workspace = TempDirGuard::new("fenix_ndb_unified_e2e");
    let db_path = workspace.path().join("nd.db3");
    let csv_path = workspace.path().join("RTE_SEG.csv");
    let ifly_navdata_dir = workspace.path().join("ifly").join("navdata");
    let tfdi_output_dir = workspace.path().join("tfdi").join("Nav-Primary");

    create_synthetic_fenix_db(&db_path);
    create_synthetic_rte_seg_csv(&csv_path);
    let ifly_route_file = create_ifly_fixture(&ifly_navdata_dir);
    fs::create_dir_all(&tfdi_output_dir).expect("create tfdi output dir");
    fs::write(tfdi_output_dir.join("Airways.json"), "[]").expect("seed Airways.json");
    fs::write(tfdi_output_dir.join("AirwayLegs.json"), "[]").expect("seed AirwayLegs.json");

    // Verify shared DB check accepts the synthetic database.
    let conn = db::open_fenix_connection(&db_path).expect("open shared fenix db");
    drop(conn);

    // Run iFly conversion.
    let ifly_targets = vec![NavdataTarget {
        source_label: "集成测试".to_string(),
        route_file: ifly_route_file.clone(),
        navdata_path: ifly_navdata_dir.clone(),
    }];
    ifly::run(
        &db_path,
        &csv_path,
        &ifly_targets,
        &IflyOptions {
            skip_layout_update: true,
            ..Default::default()
        },
    )
    .expect("iFly conversion succeeds");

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
    assert!(airports_dat.contains("ZBAD"));
    assert!(supplemental_dir.join("WPNAVAPT.txt").is_file());
    assert!(supplemental_dir.join("WPNAVAID.txt").is_file());
    assert!(supplemental_dir.join("WPNAVFIX.txt").is_file());
    let supp_ident =
        fs::read_to_string(supplemental_dir.join("FMC_Ident.txt")).expect("read FMC_Ident.txt");
    assert!(supp_ident.contains("SuppData=NAIP-2607"));

    // Run TFDi conversion on the exact same nd.db3 and RTE_SEG.csv.
    let tfdi_targets = vec![OutputLocation {
        label: "集成测试".to_string(),
        path: tfdi_output_dir.clone(),
    }];
    let results = tfdi::run(&db_path, &csv_path, &tfdi_targets, &TfdiOptions::default())
        .expect("TFDi conversion succeeds");
    assert_eq!(results.len(), 1);

    for required_json in [
        "Airports.json",
        "Runways.json",
        "Waypoints.json",
        "Navaids.json",
        "Airways.json",
        "AirwayLegs.json",
        "Terminals.json",
    ] {
        let path = tfdi_output_dir.join(required_json);
        assert!(path.is_file(), "TFDi output {required_json} should exist");
        let parsed: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read TFDi output json"))
                .expect("TFDi output should be valid JSON");
        assert!(parsed.is_array(), "{required_json} should be a JSON array");
    }

    let airways_text =
        fs::read_to_string(tfdi_output_dir.join("Airways.json")).expect("read Airways.json");
    assert!(
        airways_text.contains("Z999"),
        "Airways.json should contain Z999"
    );
    assert!(
        tfdi_output_dir
            .join("ProcedureLegs")
            .join("TermID_2.json")
            .is_file(),
        "TFDi ProcedureLegs/TermID_2.json should exist"
    );
}
