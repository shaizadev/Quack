//! Import finds the header below title and banner rows, and says where it was.

use std::path::Path;

use quack_core::*;
use rust_xlsxwriter::{Format, Workbook};
use tempfile::TempDir;

fn load_any(p: &Path) -> Sheet {
    load(p, &LoadOptions::default()).unwrap()
}

fn csv(d: &TempDir, text: &str) -> Sheet {
    let p = d.path().join("plan.csv");
    std::fs::write(&p, text).unwrap();
    load_any(&p)
}

/// `top` rows (each a list of cells) above a header and two test cases.
fn xlsx(d: &TempDir, top: &[&[&str]], merge_first: bool) -> Sheet {
    let p = d.path().join("plan.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    for (r, cells) in top.iter().enumerate() {
        if merge_first && r == 0 {
            ws.merge_range(0, 0, 0, 4, cells[0], &Format::new().set_bold()).unwrap();
            continue;
        }
        for (c, v) in cells.iter().enumerate() {
            ws.write_string(r as u32, c as u16, *v).unwrap();
        }
    }
    let h = top.len() as u32;
    for (r, row) in [["ID", "Scenario", "Expected", "Result", "Notes"], ["TC-1", "Log in", "Home", "", ""], ["TC-2", "Log out", "Login", "Pass", ""]].iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            ws.write_string(h + r as u32, c as u16, *v).unwrap();
        }
    }
    wb.save(&p).unwrap();
    load_any(&p)
}

fn ids(s: &Sheet) -> Vec<&str> {
    s.rows.iter().map(|r| r[0].as_str()).collect()
}

#[test]
fn merged_title_and_blank_row_above_the_header() {
    let d = TempDir::new().unwrap();
    let s = xlsx(&d, &[&["Checkout regression - Sprint 12"], &[]], true);
    assert_eq!(s.header_row, 2);
    assert_eq!(s.headers, ["ID", "Scenario", "Expected", "Result", "Notes"]);
    assert_eq!(ids(&s), ["TC-1", "TC-2"]);
    let schema = infer_schema(&s);
    assert!(schema.id_column().is_some() && results::result_column(&schema).is_some());
}

#[test]
fn two_title_lines_above_the_header() {
    let d = TempDir::new().unwrap();
    let s = xlsx(&d, &[&["Checkout regression"], &["Prepared by", "Sam"], &["Status", "Draft"]], false);
    assert_eq!(s.header_row, 3);
    assert_eq!(s.headers[0], "ID");
    assert_eq!(ids(&s), ["TC-1", "TC-2"]);
}

#[test]
fn a_sheet_that_starts_with_its_header_is_unchanged() {
    let d = TempDir::new().unwrap();
    let s = xlsx(&d, &[], false);
    assert_eq!((s.header_row, s.headers[0].as_str()), (0, "ID"));
    // A narrow first row with header words still wins over wider data.
    let s = csv(&d, "ID,Result\nTC-1,Pass,extra,more\nTC-2,Fail,x,y\n");
    assert_eq!((s.header_row, s.headers.len(), ids(&s)), (0, 4, vec!["TC-1", "TC-2"]));
    // Leading blank rows are counted in the row number.
    let s = xlsx(&d, &[&[], &[]], false);
    assert_eq!(s.header_row, 2);
}

#[test]
fn a_sheet_without_a_header_keeps_its_first_row_as_header() {
    let d = TempDir::new().unwrap();
    let s = csv(&d, "TC-1,Log in,Pass\nTC-2,Log out,Fail\nTC-3,Reset,\n");
    assert_eq!((s.header_row, s.headers[0].as_str(), s.rows.len()), (0, "TC-1", 2));
    // Nothing qualifies (one cell per row): the first non-blank row, as before.
    let s = csv(&d, "\nalpha\nbeta\ngamma\n");
    assert_eq!((s.header_row, s.headers[0].as_str()), (1, "alpha"));
}

#[test]
fn csv_with_a_title_line() {
    let d = TempDir::new().unwrap();
    let s = csv(&d, "Checkout regression,,,\n\nID,Scenario,Result [enum: Pass|Fail],Notes\nTC-1,a,,\nTC-2,b,Pass,\n");
    assert_eq!(s.header_row, 2, "blank lines count, as a spreadsheet app shows them");
    assert_eq!(s.headers[2], "Result [enum: Pass|Fail]");
    assert_eq!(ids(&s), ["TC-1", "TC-2"]);
    // CRLF, a quoted title over two lines, and no newline at the end.
    let s = csv(&d, "\"Checkout\r\nregression\"\r\n\r\nID,Scenario,Result\r\nTC-1,a,Pass");
    assert_eq!((s.header_row, ids(&s)), (3, vec!["TC-1"]));
    // A banner as wide as half the table but without header words loses to the hinted header.
    let s = csv(&d, "Sprint 12,Build 4.2\nID,Scenario,Result,Notes\nTC-1,a,,\n");
    assert_eq!((s.header_row, s.headers[0].as_str()), (1, "ID"));
}
