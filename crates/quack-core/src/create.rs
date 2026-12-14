//! Test sheets made inside Quack: a UTF-8 CSV whose headers carry hints
//! (`Result [enum: Pass|Fail]`), so the sheet opens with the right fields and
//! still opens in any spreadsheet app.
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use crate::session::formula_like;
use crate::{ColumnKind, Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewColumn {
    pub name: String,
    pub kind: ColumnKind,
}

fn bad(why: impl Into<String>) -> Error {
    Error::BadValue { col: 0, why: why.into() }
}

/// The header cell for `c`, after checking the name and options survive the round trip.
pub fn header_for(c: &NewColumn) -> Result<String> {
    let name = c.name.trim();
    if name.is_empty() {
        return Err(bad("every column needs a name"));
    }
    if name.contains(['[', ']']) {
        return Err(bad(format!("column \"{name}\": names can't contain [ or ]")));
    }
    let list = |items: &[String], what: &str, forbid: &[char]| -> Result<String> {
        let items: Vec<&str> = items.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).collect();
        if items.is_empty() {
            return Err(bad(format!("column \"{name}\" needs at least one {what}")));
        }
        if let Some(o) = items.iter().find(|o| o.contains(forbid) || o.contains(['[', ']'])) {
            return Err(bad(format!("column \"{name}\": {what} \"{o}\" can't contain {}", forbid.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" or "))));
        }
        Ok(items.join("|"))
    };
    Ok(match &c.kind {
        ColumnKind::Id => format!("{name} [id]"),
        ColumnKind::Info => format!("{name} [info]"),
        ColumnKind::Text => format!("{name} [text]"),
        ColumnKind::Enum { options } => format!("{name} [enum: {}]", list(options, "option", &['|'])?),
        ColumnKind::Checklist { items } => format!("{name} [checklist: {}]", list(items, "item", &['|', ';'])?),
    })
}

/// A cell as written: a spreadsheet app must not run it as a formula.
fn safe(text: &str) -> String {
    if formula_like(text) { format!("'{text}") } else { text.to_string() }
}

/// The `TC-<n>` after the highest one in `ids` (`TC-1` when there is none).
pub fn next_id(ids: &[String]) -> String {
    let n = ids.iter().filter_map(|i| i.trim().strip_prefix("TC-")?.parse::<u64>().ok()).max().unwrap_or(0);
    format!("TC-{}", n + 1)
}

/// Write a new sheet to `path` (replacing a file there: the caller asked the
/// user). Rows are padded or cut to the columns; empty ID cells get `TC-<n>`.
pub fn create_sheet(path: &Path, columns: &[NewColumn], rows: &[Vec<String>]) -> Result<()> {
    if columns.is_empty() {
        return Err(bad("a sheet needs at least one column"));
    }
    let headers = columns.iter().map(header_for).collect::<Result<Vec<_>>>()?;
    let mut seen: Vec<String> = Vec::new();
    for c in columns {
        let n = c.name.trim().to_lowercase();
        if seen.contains(&n) {
            return Err(bad(format!("two columns are called \"{}\"", c.name.trim())));
        }
        seen.push(n);
    }
    let id_col = columns.iter().position(|c| c.kind == ColumnKind::Id);
    let mut ids: Vec<String> = id_col.map(|i| rows.iter().filter_map(|r| r.get(i).cloned()).collect()).unwrap_or_default();
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(&headers)?;
    for r in rows {
        let mut rec: Vec<String> = (0..columns.len()).map(|i| r.get(i).map(|v| safe(v.trim())).unwrap_or_default()).collect();
        if let Some(i) = id_col.filter(|&i| rec[i].is_empty()) {
            rec[i] = next_id(&ids);
            ids.push(rec[i].clone());
        }
        w.write_record(&rec)?;
    }
    let bytes = w.into_inner().map_err(|e| Error::Io(e.into_error()))?;
    // Write next to the target, then rename, so a failure never leaves half a sheet.
    let tmp = path.with_extension("csv.quack-tmp");
    let res = File::create(&tmp).and_then(|mut f| f.write_all(&bytes).and_then(|()| f.sync_all())).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(res?)
}

/// Columns, rows and the worksheet's name.
pub type Table = (Vec<NewColumn>, Vec<Vec<String>>, Option<String>);

/// A sheet as the editor sees it: column names without hints, kinds as the
/// overlay would read them, the cells as written (no session results), and the
/// worksheet they came from.
pub fn read_table(path: &Path, sheet: Option<&str>) -> Result<Table> {
    let sh = crate::load(path, &crate::LoadOptions { sheet: sheet.map(String::from), ..Default::default() })?;
    let schema = crate::infer_schema(&sh);
    let cols = schema.columns.into_iter().map(|c| NewColumn { name: c.name, kind: c.kind }).collect();
    // Undo the formula guard Quack adds when it writes, so a round trip leaves text as typed.
    let rows = sh.rows.into_iter().map(|r| r.into_iter().map(|v| match v.strip_prefix('\'') { Some(t) if formula_like(t) => t.to_string(), _ => v }).collect()).collect();
    Ok((cols, rows, sh.sheet_name))
}

/// Add one test case at the end of the CSV at `path`, keeping its delimiter and
/// line endings. Values line up with the columns; an empty ID cell gets the next
/// `TC-<n>`. Only UTF-8 CSV: re-encoding someone's sheet is not ours to do.
pub fn append_row(path: &Path, values: &[String]) -> Result<()> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        return Err(Error::Unsupported("test cases can be added to CSV sheets only".into()));
    }
    let mut raw = Vec::new();
    File::open(path)?.read_to_end(&mut raw)?;
    let text = std::str::from_utf8(raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&raw))
        .map_err(|_| Error::Unsupported("test cases can be added to UTF-8 CSV sheets only".into()))?;
    let header_line = text.lines().next().ok_or(Error::Empty)?;
    // The most frequent of , ; tab in the header; a comma on a tie (one column).
    let count = |d: u8| header_line.bytes().filter(|&b| b == d).count();
    let delim = b";\t".iter().fold(b',', |best, &d| if count(d) > count(best) { d } else { best });
    let crlf = text.contains("\r\n");
    let sheet = crate::load(path, &crate::LoadOptions::default())?;
    let schema = crate::infer_schema(&sheet);
    let mut rec: Vec<String> = (0..sheet.headers.len()).map(|i| values.get(i).map(|v| safe(v.trim())).unwrap_or_default()).collect();
    if let Some(c) = schema.id_column().filter(|c| rec[c.index].is_empty()) {
        let ids: Vec<String> = sheet.rows.iter().filter_map(|r| r.get(c.index).cloned()).collect();
        rec[c.index] = next_id(&ids);
    }
    let mut w = csv::WriterBuilder::new()
        .delimiter(delim)
        .terminator(if crlf { csv::Terminator::CRLF } else { csv::Terminator::Any(b'\n') })
        .from_writer(Vec::new());
    w.write_record(&rec)?;
    let mut line = w.into_inner().map_err(|e| Error::Io(e.into_error()))?;
    if !text.is_empty() && !text.ends_with('\n') {
        line.splice(0..0, if crlf { b"\r\n".to_vec() } else { b"\n".to_vec() });
    }
    let mut f = OpenOptions::new().append(true).open(path)?;
    f.write_all(&line)?;
    f.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{infer_schema, load, LoadOptions};

    fn col(name: &str, kind: ColumnKind) -> NewColumn {
        NewColumn { name: name.into(), kind }
    }

    fn plan() -> Vec<NewColumn> {
        vec![
            col("ID", ColumnKind::Id),
            col("Scenario", ColumnKind::Info),
            col("Result", ColumnKind::Enum { options: vec!["Pass".into(), "Fail".into()] }),
            col("Checks", ColumnKind::Checklist { items: vec!["Totals".into(), "Tax".into()] }),
            col("Notes", ColumnKind::Text),
        ]
    }

    #[test]
    fn created_sheet_opens_with_the_same_fields() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("plan.csv");
        create_sheet(&p, &plan(), &[vec!["".into(), "Log in".into()], vec!["TC-7".into(), "=HYPERLINK(1)".into()], vec![]]).unwrap();
        let sh = load(&p, &LoadOptions::default()).unwrap();
        let kinds: Vec<ColumnKind> = infer_schema(&sh).columns.into_iter().map(|c| c.kind).collect();
        assert_eq!(kinds, plan().into_iter().map(|c| c.kind).collect::<Vec<_>>());
        assert_eq!(sh.rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(), ["TC-8", "TC-7", "TC-9"]);
        assert_eq!(sh.rows[1][1], "'=HYPERLINK(1)");
    }

    #[test]
    fn read_table_round_trips_what_create_wrote() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("plan.csv");
        let rows = vec![vec!["TC-1".to_string(), "=SUM(1)".into(), "Pass".into(), "Totals; Tax".into(), "- step 3 fails".into()]];
        create_sheet(&p, &plan(), &rows).unwrap();
        let (cols, back, _) = read_table(&p, None).unwrap();
        assert_eq!(cols, plan());
        assert_eq!(back, rows);
    }

    #[test]
    fn bad_columns_are_refused() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("x.csv");
        assert!(create_sheet(&p, &[col(" ", ColumnKind::Info)], &[]).is_err());
        assert!(create_sheet(&p, &[col("A", ColumnKind::Info), col("a", ColumnKind::Text)], &[]).is_err());
        assert!(create_sheet(&p, &[col("R", ColumnKind::Enum { options: vec![" ".into()] })], &[]).is_err());
        assert!(create_sheet(&p, &[col("C", ColumnKind::Checklist { items: vec!["a;b".into()] })], &[]).is_err());
        assert!(create_sheet(&p, &[col("x[1]", ColumnKind::Info)], &[]).is_err());
        assert!(!p.exists());
    }

    #[test]
    fn append_keeps_delimiter_line_endings_and_numbers_ids() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("plan.csv");
        std::fs::write(&p, "ID;Scenario;Result\r\nTC-2;a;Pass").unwrap();
        append_row(&p, &["".into(), "b; c".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "ID;Scenario;Result\r\nTC-2;a;Pass\r\nTC-3;\"b; c\";\r\n");
        assert!(append_row(&d.path().join("plan.xlsx"), &[]).is_err());
        std::fs::write(&p, b"ID,Scenario\n\xff\xfe,x\n").unwrap();
        assert!(matches!(append_row(&p, &[]), Err(Error::Unsupported(_))));
    }
}
