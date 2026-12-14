use crate::{Column, ColumnKind, Schema, Sheet};

fn dedup(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in items {
        if !i.is_empty() && !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

fn options(s: &str) -> Vec<String> {
    dedup(s.split('|').map(|o| o.trim().to_string()))
}

/// Parse a header like `Result [enum: Pass|Fail]` into (`"Result"`, Some(kind)).
/// Supported hints: `[id]`, `[info]`, `[text]`, `[enum: a|b|c]`,
/// `[checklist: a|b|c]`. Hint names are case-insensitive. No hint -> None.
pub fn parse_header_hint(header: &str) -> (String, Option<ColumnKind>) {
    let trimmed = header.trim();
    let plain = (trimmed.to_string(), None);
    let Some(body) = trimmed.strip_suffix(']') else { return plain };
    let Some(open) = body.rfind('[') else { return plain };
    let hint = body[open + 1..].trim();
    let name = body[..open].trim().to_string();
    let (tag, rest) = match hint.split_once(':') {
        Some((t, r)) => (t.trim().to_ascii_lowercase(), Some(r)),
        None => (hint.to_ascii_lowercase(), None),
    };
    let kind = match (tag.as_str(), rest) {
        ("id", None) => ColumnKind::Id,
        ("info", None) => ColumnKind::Info,
        ("text", None) => ColumnKind::Text,
        ("enum", Some(r)) => match options(r) {
            o if o.is_empty() => return plain,
            options => ColumnKind::Enum { options },
        },
        // Cells store checklists joined by ";", so an item may not contain one:
        // `[checklist: a;b|c]` means the items a, b, c.
        ("checklist", Some(r)) => match dedup(options(r).iter().flat_map(|o| o.split(';')).map(|i| i.trim().to_string())) {
            o if o.is_empty() => return plain,
            items => ColumnKind::Checklist { items },
        },
        _ => return plain,
    };
    (name, Some(kind))
}

fn is_id_value(v: &str) -> bool {
    match v.split_once('-') {
        Some((a, b)) => {
            !a.is_empty()
                && a.chars().all(|c| c.is_ascii_alphabetic())
                && !b.is_empty()
                && b.chars().all(|c| c.is_ascii_digit())
        }
        None => false,
    }
}

/// Decide a kind for every column: header hint first, otherwise from the
/// header name and the values (see module tests for the rules).
pub fn infer_schema(sheet: &Sheet) -> Schema {
    let mut have_id = false;
    let mut columns = Vec::new();
    for (index, header) in sheet.headers.iter().enumerate() {
        let (name, hint) = parse_header_hint(header);
        let kind = match hint {
            Some(k) => k,
            None => {
                let vals: Vec<&str> = sheet
                    .rows
                    .iter()
                    .map(|r| r.get(index).map_or("", |s| s.trim()))
                    .collect();
                infer_kind(&name, &vals, have_id)
            }
        };
        have_id |= kind == ColumnKind::Id;
        columns.push(Column { index, name, kind });
    }
    Schema { columns }
}

/// Distinct values ignoring ASCII case, each kept in its first-seen spelling,
/// so `PASS` and `Pass` become one option.
fn dedup_ci<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in items {
        if !i.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(i)) {
            out.push(i.to_string());
        }
    }
    out
}

/// Values look like ids: at most 10% blank, and of the non-empty ones at
/// least 90% match the id pattern and at least 90% are unique. One odd,
/// blank or duplicated id must not demote the column to Info.
fn looks_like_ids(vals: &[&str], nonempty: &[&str]) -> bool {
    let (n, ne) = (vals.len(), nonempty.len());
    let matching = nonempty.iter().filter(|v| is_id_value(v)).count();
    let unique = dedup(nonempty.iter().map(|v| v.to_string())).len();
    ne > 0 && (n - ne) * 10 <= n && matching * 10 >= ne * 9 && unique * 10 >= ne * 9
}

/// A whole word `result`, `status` or `outcome`, plural allowed.
fn is_result_word(w: &str) -> bool {
    ["result", "results", "status", "statuses", "outcome", "outcomes"].contains(&w)
}

fn infer_kind(name: &str, vals: &[&str], have_id: bool) -> ColumnKind {
    let h = name.to_ascii_lowercase();
    let nonempty: Vec<&str> = vals.iter().copied().filter(|v| !v.is_empty()).collect();
    let distinct = dedup_ci(nonempty.iter().copied());

    let id_name = ["id", "key", "test id", "case id", "tc id"].contains(&h.as_str());
    if !have_id && (id_name || looks_like_ids(vals, &nonempty)) {
        return ColumnKind::Id;
    }
    if ["note", "comment", "actual"].iter().any(|k| h.contains(k)) {
        return ColumnKind::Text;
    }
    let words: Vec<&str> = h.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.first() == Some(&"expected") {
        return ColumnKind::Info;
    }
    if words.iter().any(|w| is_result_word(w)) {
        let mut options = Vec::new();
        for d in ["Pass", "Fail", "Blocked", "Skip"] {
            let seen = distinct.iter().find(|o| o.eq_ignore_ascii_case(d));
            options.push(seen.cloned().unwrap_or_else(|| d.to_string()));
        }
        for o in distinct {
            // "Not run" and the like mean no result: nothing to pick.
            let placeholder = crate::results::status_of(&o) == crate::results::Status::Empty;
            if !placeholder && !options.iter().any(|x| x.eq_ignore_ascii_case(&o)) {
                options.push(o);
            }
        }
        return ColumnKind::Enum { options };
    }
    if h.contains("checks") || h.contains("checklist") {
        // Split on ';' only, matching how Session reads checklist cells.
        let items = dedup(nonempty.iter().flat_map(|v| v.split(';').map(|s| s.trim().to_string())));
        return ColumnKind::Checklist { items };
    }
    if nonempty.len() >= 3
        && distinct.len() <= 6
        && nonempty.iter().all(|v| v.chars().count() <= 24)
        && distinct.len() < nonempty.len()
    {
        return ColumnKind::Enum { options: distinct };
    }
    ColumnKind::Info
}
