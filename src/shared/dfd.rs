use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension};

pub fn area_tail_start_rowid(conn: &Connection, table: &str) -> Result<Option<i64>> {
    let sql = format!("SELECT MAX(rowid) FROM {table} WHERE area_code = 'USA'");
    let max_rowid: Option<i64> = conn
        .query_row(&sql, [], |row| row.get(0))
        .optional()
        .with_context(|| format!("查询 {table} 增量边界 (area_code='USA') 失败"))?
        .flatten();
    Ok(max_rowid)
}

pub fn freq_to_packed_bcd(freq: f64) -> i64 {
    if !freq.is_finite() || freq <= 0.0 {
        return 0;
    }
    let mut digits_val = (freq * 10_000.0).round() as u64;
    let mut bcd = 0u64;
    let mut shift = 0u32;
    while digits_val > 0 && shift < 64 {
        let digit = digits_val % 10;
        bcd |= digit << shift;
        digits_val /= 10;
        shift += 4;
    }
    bcd as i64
}

pub fn parse_vhf_navaid_class(navaid_class: &str) -> (i64, &'static str) {
    let bytes = navaid_class.as_bytes();
    let b0 = bytes.first().copied().unwrap_or(b' ');
    let b1 = bytes.get(1).copied().unwrap_or(b' ');
    let type_code = match (b0, b1) {
        (b'V', b' ') => 1,
        (b'V', b'T') => 2,
        (b' ', b'T' | b'M') => 3,
        (b'V', b'D') => 4,
        (b' ', b'I') => 8,
        (b' ', b'D') => 9,
        _ => 1,
    };

    let b2 = bytes.get(2).copied().unwrap_or(b' ');
    let usage = match b2 {
        b'H' => "B",
        b'L' => "T",
        b'T' | b'U' => "H",
        _ => "H",
    };

    (type_code, usage)
}

pub fn parse_ndb_navaid_class(navaid_class: &str) -> &'static str {
    let bytes = navaid_class.as_bytes();
    let b2 = bytes.get(2).copied().unwrap_or(b' ');
    let b3 = bytes.get(3).copied().unwrap_or(b' ');
    match b2 {
        b'H' => "B",
        b'L' => "T",
        b'M' => "L",
        b' ' if b3 == b' ' => "B",
        _ => "H",
    }
}

pub fn is_ils_dme_class(navaid_class: &str) -> bool {
    navaid_class.as_bytes().get(1) == Some(&b'I')
}

pub fn map_runway_surface(surface_code: Option<&str>) -> &'static str {
    match surface_code.map(str::trim) {
        Some("ASPH" | "BITU" | "BRCK" | "CONC" | "MACA" | "PAVD" | "SELD" | "TARM") => "ASP",
        Some("WATE") => "WAT",
        Some("UNKN") | None => "U",
        _ => "GRE",
    }
}

pub fn map_ils_category(category: Option<&str>) -> i64 {
    match category.map(str::trim) {
        Some("1") => 1,
        Some("2") => 2,
        Some("3" | "I" | "L") => 3,
        _ => 0,
    }
}

pub fn strip_runway_prefix(ident: &str) -> &str {
    let trimmed = ident.trim();
    trimmed.strip_prefix("RW").unwrap_or(trimmed)
}

pub fn is_fly_over(waypoint_description_code: Option<&str>) -> bool {
    matches!(
        waypoint_description_code.and_then(|s| s.as_bytes().get(1)),
        Some(b'Y' | b'B')
    )
}

pub fn is_missed_approach_point(waypoint_description_code: Option<&str>) -> bool {
    waypoint_description_code.and_then(|s| s.as_bytes().get(3)) == Some(&b'M')
}

fn format_alt_feet(alt: i64) -> String {
    if alt >= 0 {
        format!("{alt:05}")
    } else {
        alt.to_string()
    }
}

pub fn format_leg_altitude(
    wpt_desc: Option<&str>,
    alt_desc: Option<&str>,
    alt1: Option<i64>,
    alt2: Option<i64>,
) -> Option<String> {
    if is_missed_approach_point(wpt_desc) {
        return Some("MAP".to_string());
    }
    match alt_desc.map(str::trim) {
        Some("+" | "J") => alt1.map(|a| format!("{}A", format_alt_feet(a))),
        Some("-") => alt1.map(|a| format!("{}B", format_alt_feet(a))),
        Some("B") => match (alt1, alt2) {
            (Some(a1), Some(a2)) => {
                Some(format!("{}B{}A", format_alt_feet(a1), format_alt_feet(a2)))
            }
            (Some(a1), None) => Some(format!("{}B", format_alt_feet(a1))),
            (None, Some(a2)) => Some(format!("{}A", format_alt_feet(a2))),
            (None, None) => None,
        },
        _ => alt1.map(format_alt_feet),
    }
}

pub fn map_speed_limit_description(desc: Option<&str>) -> Option<&'static str> {
    match desc.map(str::trim) {
        Some("+") => Some("A"),
        Some("-") => Some("B"),
        _ => None,
    }
}

pub fn convert_vertical_angle(vertical_angle: Option<f64>) -> Option<f64> {
    vertical_angle.map(|v| if v == 0.0 { 0.0 } else { -v })
}

pub fn convert_leg_distance(distance_time: Option<f64>, dist_or_time: Option<&str>) -> Option<f64> {
    if dist_or_time.map(str::trim) == Some("T") && distance_time.is_some() {
        Some(4.0)
    } else {
        distance_time
    }
}

pub fn expand_runway_transition(transition: &str, airport_runways: &[String]) -> Vec<String> {
    let bytes = transition.as_bytes();
    if bytes.len() == 5
        && transition.starts_with("RW")
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_digit()
        && bytes[4] == b'B'
    {
        let prefix = &transition[..4];
        let mut matched: Vec<String> = airport_runways
            .iter()
            .filter_map(|rwy| {
                let normalized = if rwy.starts_with("RW") {
                    rwy.to_string()
                } else {
                    format!("RW{rwy}")
                };
                (normalized.starts_with(prefix) && normalized.len() >= 5).then_some(normalized)
            })
            .collect();
        matched.sort();
        matched.dedup();
        if !matched.is_empty() {
            return matched;
        }
        return vec![format!("{prefix}L"), format!("{prefix}R")];
    }
    vec![transition.to_string()]
}

pub fn is_waypoint_ref_table(ref_table: Option<&str>) -> bool {
    matches!(ref_table, Some("EA" | "PC" | "D " | "DB" | "PN"))
}

pub fn is_recommended_navaid_table(ref_table: Option<&str>) -> bool {
    matches!(ref_table, Some("D " | "DB" | "PN"))
}

pub fn is_center_waypoint_leg(path_termination: &str, center_ref_table: Option<&str>) -> bool {
    path_termination == "RF" || center_ref_table == Some("PC")
}

pub fn extract_iap_runway(proc_ident: &str, fallback_pg_ident: Option<&str>) -> Option<String> {
    let bytes = proc_ident.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_uppercase()
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
    {
        let end = if bytes
            .get(3)
            .is_some_and(|b| matches!(b, b'L' | b'R' | b'C'))
        {
            4
        } else {
            3
        };
        return Some(proc_ident[1..end].to_string());
    }
    fallback_pg_ident.map(|ident| strip_runway_prefix(ident).to_string())
}

pub fn format_iap_full_name(
    proc_ident: &str,
    approach_route_type: Option<&str>,
    rwy: Option<&str>,
) -> String {
    let code = approach_route_type.or_else(|| proc_ident.get(..1));
    let label = match code.map(str::trim) {
        Some("R") => "RNAV",
        Some("I") => "ILS",
        Some("D" | "S") => "VORDME",
        Some("L") => "LOC",
        Some("N") => "NDB",
        Some("Q") => "NDBDME",
        Some("J") => "GLS",
        Some("V") => "VOR",
        Some("T") => "TACAN",
        Some("B") => "LOCDME",
        Some("X") => "LDA",
        Some("P") => "GPS",
        Some("G") => "IGS",
        Some("F") => "SDF",
        _ => "",
    };
    match (label.is_empty(), rwy) {
        (false, Some(rwy)) if !rwy.is_empty() => format!("{proc_ident} {label} {rwy}"),
        (false, _) => format!("{proc_ident} {label}"),
        (true, _) => proc_ident.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    #[test]
    fn encodes_frequencies_to_packed_bcd() {
        assert_eq!(freq_to_packed_bcd(110.55), 17_847_552);
        assert_eq!(freq_to_packed_bcd(113.1), 18_026_496);
        assert_eq!(freq_to_packed_bcd(113.8), 18_055_168);
        assert_eq!(freq_to_packed_bcd(332.0), 53_608_448);
        assert_eq!(freq_to_packed_bcd(552.0), 89_260_032);
        assert_eq!(format!("{:08X}", freq_to_packed_bcd(110.55)), "01105500");
        assert_eq!(freq_to_packed_bcd(0.0), 0);
        assert_eq!(freq_to_packed_bcd(-1.0), 0);
    }

    #[test]
    fn parses_vhf_and_ndb_navaid_classes() {
        assert_eq!(parse_vhf_navaid_class("V H  "), (1, "B"));
        assert_eq!(parse_vhf_navaid_class("VTLW "), (2, "T"));
        assert_eq!(parse_vhf_navaid_class(" TH  "), (3, "B"));
        assert_eq!(parse_vhf_navaid_class(" MU  "), (3, "H"));
        assert_eq!(parse_vhf_navaid_class("VDH  "), (4, "B"));
        assert_eq!(parse_vhf_navaid_class("VDUT "), (4, "H"));
        assert_eq!(parse_vhf_navaid_class(" IT N"), (8, "H"));
        assert_eq!(parse_vhf_navaid_class(" DL  "), (9, "T"));

        assert!(is_ils_dme_class(" IT  "));
        assert!(!is_ils_dme_class("VDH  "));

        assert_eq!(parse_ndb_navaid_class("H    "), "B");
        assert_eq!(parse_ndb_navaid_class("H  W "), "H");
        assert_eq!(parse_ndb_navaid_class("H  A "), "H");
        assert_eq!(parse_ndb_navaid_class("H H  "), "B");
        assert_eq!(parse_ndb_navaid_class("H HW "), "B");
        assert_eq!(parse_ndb_navaid_class("H LW "), "T");
        assert_eq!(parse_ndb_navaid_class("H MW "), "L");
        assert_eq!(parse_ndb_navaid_class("HOLW "), "T");
        assert_eq!(parse_ndb_navaid_class("HMMW "), "L");
        assert_eq!(parse_ndb_navaid_class("HO W "), "H");
    }

    #[test]
    fn maps_surface_category_and_runway_prefix() {
        assert_eq!(map_runway_surface(Some("ASPH")), "ASP");
        assert_eq!(map_runway_surface(Some("CONC")), "ASP");
        assert_eq!(map_runway_surface(Some("BITU")), "ASP");
        assert_eq!(map_runway_surface(Some("WATE")), "WAT");
        assert_eq!(map_runway_surface(Some("UNKN")), "U");
        assert_eq!(map_runway_surface(None), "U");
        assert_eq!(map_runway_surface(Some("GRAS")), "GRE");

        assert_eq!(map_ils_category(Some("1")), 1);
        assert_eq!(map_ils_category(Some("2")), 2);
        assert_eq!(map_ils_category(Some("3")), 3);
        assert_eq!(map_ils_category(Some("I")), 3);
        assert_eq!(map_ils_category(Some("L")), 3);
        assert_eq!(map_ils_category(Some("0")), 0);
        assert_eq!(map_ils_category(None), 0);

        assert_eq!(strip_runway_prefix("RW01L"), "01L");
        assert_eq!(strip_runway_prefix("09"), "09");
    }

    #[test]
    fn parses_fly_over_and_map_flags_safely() {
        assert!(!is_fly_over(None));
        assert!(!is_fly_over(Some("E")));
        assert!(is_fly_over(Some("EY  ")));
        assert!(is_fly_over(Some("GB  ")));
        assert!(!is_fly_over(Some("E   ")));

        // Index 3 == 'M' is MAP; index 2 == 'M' is missed approach segment only.
        assert!(!is_missed_approach_point(None));
        assert!(!is_missed_approach_point(Some("E")));
        assert!(!is_missed_approach_point(Some("E M ")));
        assert!(is_missed_approach_point(Some("GY M")));
    }

    #[test]
    fn formats_leg_altitudes_and_speed_and_vnav_and_distance() {
        assert_eq!(
            format_leg_altitude(Some("GY M"), Some("+"), Some(1500), None),
            Some("MAP".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("+"), Some(3000), None),
            Some("03000A".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("J"), Some(6000), None),
            Some("06000A".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("-"), Some(2000), None),
            Some("02000B".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("B"), Some(11000), Some(6500)),
            Some("11000B06500A".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("@"), Some(4000), None),
            Some("04000".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("G"), Some(1800), None),
            Some("01800".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("H"), Some(1800), None),
            Some("01800".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, Some("I"), Some(1800), None),
            Some("01800".to_string())
        );
        assert_eq!(
            format_leg_altitude(None, None, Some(-50), None),
            Some("-50".to_string())
        );

        assert_eq!(map_speed_limit_description(Some("+")), Some("A"));
        assert_eq!(map_speed_limit_description(Some("-")), Some("B"));
        assert_eq!(map_speed_limit_description(Some("@")), None);
        assert_eq!(map_speed_limit_description(None), None);

        assert_eq!(convert_vertical_angle(Some(-3.0)), Some(3.0));
        assert_eq!(convert_vertical_angle(Some(0.0)), Some(0.0));
        assert_eq!(convert_vertical_angle(None), None);

        assert_eq!(convert_leg_distance(Some(1.0), Some("T")), Some(4.0));
        assert_eq!(convert_leg_distance(Some(1.5), Some("T")), Some(4.0));
        assert_eq!(convert_leg_distance(None, Some("T")), None);
        assert_eq!(convert_leg_distance(Some(5.5), Some("D")), Some(5.5));
        assert_eq!(convert_leg_distance(Some(5.5), None), Some(5.5));
    }

    #[test]
    fn expands_parallel_runway_transitions_and_iap_metadata() {
        let rwys = vec![
            "RW36L".to_string(),
            "RW36R".to_string(),
            "RW36C".to_string(),
            "RW18L".to_string(),
        ];
        assert_eq!(
            expand_runway_transition("RW36B", &rwys),
            vec!["RW36C", "RW36L", "RW36R"]
        );
        assert_eq!(
            expand_runway_transition("RW09B", &rwys),
            vec!["RW09L", "RW09R"]
        );
        assert_eq!(expand_runway_transition("RW36L", &rwys), vec!["RW36L"]);

        assert_eq!(extract_iap_runway("I01L", None), Some("01L".to_string()));
        assert_eq!(extract_iap_runway("D22", None), Some("22".to_string()));
        assert_eq!(
            extract_iap_runway("RNVA", Some("RW15")),
            Some("15".to_string())
        );
        assert_eq!(
            format_iap_full_name("I01L", Some("I"), Some("01L")),
            "I01L ILS 01L"
        );
        assert_eq!(
            format_iap_full_name("D22", Some("S"), Some("22")),
            "D22 VORDME 22"
        );
        assert_eq!(format_iap_full_name("LOCB", Some("L"), None), "LOCB LOC");

        assert!(is_waypoint_ref_table(Some("EA")));
        assert!(is_waypoint_ref_table(Some("PC")));
        assert!(is_waypoint_ref_table(Some("D ")));
        assert!(!is_waypoint_ref_table(Some("PG")));
        assert!(!is_waypoint_ref_table(Some("PA")));

        assert!(is_recommended_navaid_table(Some("D ")));
        assert!(!is_recommended_navaid_table(Some("PI")));
        assert!(!is_recommended_navaid_table(Some("PT")));

        assert!(is_center_waypoint_leg("RF", Some("PC")));
        assert!(!is_center_waypoint_leg("CF", Some("PA")));
    }

    #[test]
    fn finds_area_tail_start_rowid() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tbl_pa_airports (area_code TEXT);
             INSERT INTO tbl_pa_airports VALUES ('AFR'), ('USA'), ('USA'), ('EEU');",
        )
        .unwrap();
        assert_eq!(
            area_tail_start_rowid(&conn, "tbl_pa_airports").unwrap(),
            Some(3)
        );

        conn.execute_batch("DELETE FROM tbl_pa_airports WHERE area_code = 'USA';")
            .unwrap();
        assert_eq!(
            area_tail_start_rowid(&conn, "tbl_pa_airports").unwrap(),
            None
        );
    }
}
