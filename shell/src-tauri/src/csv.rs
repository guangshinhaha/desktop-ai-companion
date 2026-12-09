//! Reads a CSV file on this machine for a list run (TD 6). Nothing leaves the device and nothing is logged.
//! Errors name a row number or a column name, never a cell's content (PDPA).
//!
//! Excel (.xlsx) is not read: Shin closed #11 as "Numbers and Sheets only". Save the sheet as CSV.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ROWS: usize = 5000;
pub const MAX_COLUMNS: usize = 64;
/// Same as the executor's `RunInputs.maxValueLength`: a longer value would be refused there anyway.
pub const MAX_VALUE_CHARS: usize = 256;
const MAX_DUPLICATE_PAIRS: usize = 20;

#[derive(Debug, PartialEq)]
pub struct Csv {
    pub header: Vec<String>,
    /// Data rows, trimmed. Row `n` of the run is `rows[n - 1]`.
    pub rows: Vec<Vec<String>>,
}

/// What the task asks for, per input.
#[derive(Debug, Clone, PartialEq)]
pub struct InputSpec {
    pub name: String,
    pub choices: Option<Vec<String>>,
}

/// The inputs a saved task declares, from its body.
pub fn task_inputs(task: &Value) -> Vec<InputSpec> {
    task["inputs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    let name = i["name"].as_str()?.to_string();
                    let choices = if i["type"] == "choice" {
                        i["choices"].as_array().map(|c| c.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    } else {
                        None
                    };
                    Some(InputSpec { name, choices })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses CSV text: comma separated, `"` quoting with `""` for a quote, a leading byte-order mark ignored,
/// blank lines skipped. Every row must have the first row's width.
///
/// `has_header` is the officer's word that the first row holds column names. Without it the first row is data
/// like any other and the columns are called "Column 1", "Column 2" and so on: a person's details are never
/// taken for a column name, so they are never shown or stored as one.
pub fn parse(bytes: &[u8], has_header: bool) -> Result<Csv, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!("the file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text; save the sheet as CSV (UTF-8)".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);

    let mut records: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut quoted = false; // this cell had quotes: a quoted empty cell is still a cell
    let mut chars = text.chars().peekable();
    let end_cell =|row: &mut Vec<String>, cell: &mut String, quoted: &mut bool| {
        row.push(cell.trim().to_string());
        cell.clear();
        *quoted = false;
    };
    let cap = MAX_ROWS + usize::from(has_header);
    while let Some(c) = chars.next() {
        if !in_quotes && quoted && !matches!(c, ',' | '\r' | '\n') {
            // After a closing quote only spaces may come before the comma or the end of the line.
            if !c.is_whitespace() {
                return Err(format!("line {} has text after a closing quote", records.len() + 1));
            }
            continue;
        }
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => in_quotes = false,
                _ => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.trim().is_empty() => {
                in_quotes = true;
                quoted = true;
                cell.clear();
            }
            ',' => end_cell(&mut row, &mut cell, &mut quoted),
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                let blank = row.is_empty() && cell.is_empty() && !quoted;
                if !blank {
                    end_cell(&mut row, &mut cell, &mut quoted);
                    records.push(std::mem::take(&mut row));
                }
            }
            _ => cell.push(c),
        }
        if records.len() > cap {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
    }
    if in_quotes {
        return Err("a quoted value is never closed".into());
    }
    if !(row.is_empty() && cell.is_empty() && !quoted) {
        end_cell(&mut row, &mut cell, &mut quoted);
        records.push(row);
        if records.len() > cap {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
    }

    let width = records.first().ok_or("the file is empty")?.len();
    if width > MAX_COLUMNS {
        return Err(format!("more than {MAX_COLUMNS} columns"));
    }
    let bad = |v: &String| v.chars().any(|c| c.is_control() || crate::approval::hidden_char(c));
    let mut it = records.into_iter();
    let header: Vec<String> = if has_header {
        let h = it.next().unwrap_or_default();
        if h.iter().any(|h| h.is_empty()) {
            return Err("a column has no name in the first row".into());
        }
        if h.iter().any(bad) {
            return Err("a column name holds a control or hidden character".into());
        }
        // By position: if the box was ticked wrongly, a "name" is a cell.
        let mut seen = BTreeMap::new();
        for (i, name) in h.iter().enumerate() {
            if let Some(first) = seen.insert(name.as_str(), i) {
                return Err(format!("columns {} and {} have the same name", first + 1, i + 1));
            }
        }
        h
    } else {
        (1..=width).map(|i| format!("Column {i}")).collect()
    };
    let rows: Vec<Vec<String>> = it.collect();
    if rows.is_empty() {
        return Err("the file has no rows".into());
    }
    for (i, r) in rows.iter().enumerate() {
        if r.len() != header.len() {
            return Err(format!("row {} has {} values but there are {} columns", i + 1, r.len(), header.len()));
        }
        if r.iter().any(bad) {
            return Err(format!("row {} holds a control or hidden character", i + 1));
        }
    }
    Ok(Csv { header, rows })
}

/// Reads and parses a file. `.xlsx` and `.xls` are refused in plain words.
pub fn read_file(path: &std::path::Path, has_header: bool) -> Result<(Csv, Vec<u8>), String> {
    let bytes = read_bytes(path)?;
    let csv = parse(&bytes, has_header)?;
    Ok((csv, bytes))
}

/// The file's bytes, read once: what is fingerprinted is what is parsed.
pub fn read_bytes(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
    if matches!(ext.as_deref(), Some("xlsx") | Some("xls")) {
        return Err("Excel files are not read yet. Save the sheet as CSV and pick that.".into());
    }
    // The file itself, not a link to somewhere else.
    let meta = std::fs::symlink_metadata(path).map_err(|_| "cannot open the file".to_string())?;
    if !meta.is_file() {
        return Err("that is not a file".into());
    }
    if meta.len() as usize > MAX_FILE_BYTES {
        return Err(format!("the file is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024));
    }
    std::fs::read(path).map_err(|_| "cannot read the file".to_string())
}

/// SHA-256 of the file's bytes, as lowercase hex. A run remembers this so a resume can refuse a file that changed.
pub fn fingerprint(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Maps each task input to the position (from 1) of the column of the same name, when there is one.
/// Positions, not names: a name is a cell when the header box was ticked wrongly, and a run never keeps one (#132).
pub fn suggest_mapping(header: &[String], inputs: &[InputSpec]) -> BTreeMap<String, usize> {
    inputs
        .iter()
        .filter_map(|i| header.iter().position(|h| h == &i.name).map(|p| (i.name.clone(), p + 1)))
        .collect()
}

/// What the list run screen may know before Start: column names, counts and row numbers, never a data cell.
pub fn preview(file: &Csv, bytes: &[u8], task: &Value, header: bool) -> Value {
    let inputs = task_inputs(task);
    let names: Vec<&String> = inputs.iter().map(|i| &i.name).collect();
    let (pairs, total) = duplicate_rows(file);
    json!({
        "columns": file.header,
        // Sent back with Start: a file that changed since this read is refused, so a position never lands on another column.
        "fingerprint": fingerprint(bytes),
        "rows": file.rows.len(),
        "inputs": names,
        "suggested": if header { suggest_mapping(&file.header, &inputs) } else { Default::default() },
        "approval_steps": crate::listrun::approval_steps(task),
        // Why Start is refused, in the shell's words; null when the task may run over a list.
        "refusal": crate::listrun::refusal(task).map(|r| r.text()),
        "duplicate_rows": { "pairs": pairs, "total": total },
    })
}

/// Rows whose every cell matches an earlier row, as (first such row, this row), numbered from 1 as in the run.
/// The first `MAX_DUPLICATE_PAIRS` pairs, and how many there are in all.
fn duplicate_rows(csv: &Csv) -> (Vec<(usize, usize)>, usize) {
    let mut first = std::collections::HashMap::new();
    let (mut pairs, mut total) = (Vec::new(), 0);
    for (i, row) in csv.rows.iter().enumerate() {
        let earlier = *first.entry(row).or_insert(i + 1);
        if earlier != i + 1 {
            total += 1;
            if pairs.len() < MAX_DUPLICATE_PAIRS {
                pairs.push((earlier, i + 1));
            }
        }
    }
    (pairs, total)
}

/// One value that cannot be typed. Names the row and the input, never the value.
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub row: usize,
    pub input: String,
    pub why: &'static str,
}

/// The inputs object for each row, in row order. `mapping` is input name to column position, from 1. Refuses
/// before any row runs: an unmapped input, a position outside the file, or any row whose value is empty, too
/// long or not one of a choice input's choices. Up to 20 problems are listed. No message holds a header cell.
pub fn build_rows(csv: &Csv, mapping: &BTreeMap<String, usize>, inputs: &[InputSpec]) -> Result<Vec<Value>, String> {
    let mut cols: Vec<(&InputSpec, usize)> = Vec::new();
    for spec in inputs {
        let n = *mapping.get(&spec.name).ok_or_else(|| format!("the input \"{}\" is not matched to a column", spec.name))?;
        if n == 0 || n > csv.header.len() {
            return Err(format!("the input \"{}\" is matched to column {n}, but the file has {} columns", spec.name, csv.header.len()));
        }
        cols.push((spec, n - 1));
    }
    if let Some(extra) = mapping.keys().find(|k| !inputs.iter().any(|i| &i.name == *k)) {
        return Err(format!("\"{extra}\" is not an input of this task"));
    }
    let mut problems: Vec<Problem> = Vec::new();
    let mut out = Vec::with_capacity(csv.rows.len());
    for (r, row) in csv.rows.iter().enumerate() {
        let mut obj = Map::new();
        for (spec, idx) in &cols {
            let v = &row[*idx];
            let why = if v.is_empty() {
                Some("is empty")
            } else if v.chars().count() > MAX_VALUE_CHARS {
                Some("is too long")
            } else if spec.choices.as_ref().is_some_and(|c| !c.contains(v)) {
                Some("is not one of the choices")
            } else {
                None
            };
            if let Some(why) = why {
                problems.push(Problem { row: r + 1, input: spec.name.clone(), why });
            }
            obj.insert(spec.name.clone(), json!(v));
        }
        out.push(Value::Object(obj));
    }
    if !problems.is_empty() {
        let shown: Vec<String> = problems.iter().take(20).map(|p| format!("row {} {} {}", p.row, p.input, p.why)).collect();
        let more = if problems.len() > 20 { format!(" (and {} more)", problems.len() - 20) } else { String::new() };
        return Err(format!("fix the file first: {}{more}", shown.join("; ")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Most tests have a header row.
    fn parse(b: &[u8]) -> Result<Csv, String> {
        super::parse(b, true)
    }

    fn spec(n: &str) -> InputSpec {
        InputSpec { name: n.into(), choices: None }
    }

    #[test]
    fn parses_quotes_commas_newlines_bom_and_crlf() {
        let c = parse("\u{feff}a,b\r\n\"x, y\",\"he said \"\"hi\"\"\"\r\nplain, z \r\n\r\n".as_bytes()).unwrap();
        assert_eq!(c.header, vec!["a", "b"]);
        assert_eq!(c.rows[0], vec!["x, y", "he said \"hi\""]);
        assert_eq!(c.rows[1], vec!["plain", "z"]);
        assert_eq!(c.rows.len(), 2);
    }

    #[test]
    fn a_line_break_inside_a_value_is_refused_not_typed_into_a_field() {
        assert!(parse(b"a\n\"x\ny\"\n").unwrap_err().contains("row 1"));
    }

    #[test]
    fn a_file_without_a_final_newline_keeps_its_last_row() {
        assert_eq!(parse(b"a,b\n1,2").unwrap().rows, vec![vec!["1", "2"]]);
    }

    #[test]
    fn refusals_name_the_row_never_the_value() {
        let e = parse(b"a,b\n1,2\nsecret-only\n").unwrap_err();
        assert!(e.contains("row 2") && !e.contains("secret"));
        assert!(parse(b"a,a\n1,2\n").is_err());
        assert!(parse(b"a,b\n").is_err());
        assert!(parse(b"").is_err());
        assert!(parse(b"a,b\n\"1,2\n").is_err());
        assert!(parse(b"a\n\x07\n").unwrap_err().contains("row 1"));
        assert!(parse(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn a_repeated_column_name_is_refused_by_position_never_by_value() {
        // The officer wrongly ticked "the first row holds column names", so that row is a person's details.
        let e = parse(b"x,Ann Test,y,Ann Test\n1,2,3,4\n").unwrap_err();
        assert!(e.contains("columns 2 and 4"), "{e}");
        assert!(!e.contains("Ann"), "{e}");
    }

    #[test]
    fn the_preview_pairs_identical_whole_rows_by_number_and_holds_no_cell() {
        // Rows 3 and 4 repeat rows 1 and 2 once trimmed. Row 5 differs from row 1 in a column the task does not use.
        let c = parse(b"full_name,note\nAnn Test,a\nBo Test,b\n Ann Test ,\"a\"\nBo Test,b\nAnn Test,z\nAnn Test,a\n").unwrap();
        let task = json!({"inputs":[{"name":"full_name","type":"text"}]});
        let p = preview(&c, b"", &task, true);
        assert_eq!(p["duplicate_rows"], json!({"pairs": [[1, 3], [2, 4], [1, 6]], "total": 3}));
        assert!(!p.to_string().contains("Ann") && !p.to_string().contains("Bo Test"));
        // With no header the first row is data and is compared like any other.
        let c = super::parse(b"Ann Test\nAnn Test\n", false).unwrap();
        let p = preview(&c, b"", &task, false);
        assert_eq!(p["duplicate_rows"], json!({"pairs": [[1, 2]], "total": 1}));
        assert!(!p.to_string().contains("Ann"));
    }

    #[test]
    fn the_preview_counts_steps_by_the_shells_rule_and_says_why_it_refuses() {
        let c = parse(b"a\n1\n").unwrap();
        let task = |steps: Value| json!({ "steps": steps });
        let step = |action: &str, role: &str, flag: &str| json!({"action": action, "target": {"role": role}, "consequential": flag});
        // A press flagged `no` still asks: the old count (`consequential != "no"`) gave 0 here.
        let p = preview(&c, b"", &task(json!([step("press", "AXButton", "no")])), true);
        assert_eq!(p["approval_steps"], 1);
        assert_eq!(p["refusal"], Value::Null);
        // A step that cannot be read counts nothing: the old count gave 1 for the good step beside it.
        let p = preview(&c, b"", &task(json!([step("press", "AXButton", "yes"), json!({"action": "press"})])), true);
        assert_eq!(p["approval_steps"], 0);
        assert_eq!(p["refusal"], crate::listrun::Refusal::Unreadable.text());
        // Readable, but nothing the shell can be sure asks.
        let p = preview(&c, b"", &task(json!([step("set_value", "AXTextField", "no")])), true);
        assert_eq!(p["approval_steps"], 0);
        assert_eq!(p["refusal"], crate::listrun::Refusal::NoneSure.text());
    }

    #[test]
    fn the_preview_lists_at_most_20_pairs_and_counts_them_all() {
        let c = parse(format!("a\n{}", "x\n".repeat(26)).as_bytes()).unwrap();
        let d = preview(&c, b"", &json!({}), true)["duplicate_rows"].clone();
        assert_eq!(d["pairs"].as_array().unwrap().len(), 20);
        assert_eq!(d["pairs"][19], json!([1, 21]));
        assert_eq!(d["total"], 25);
        let none = parse(b"a,b\n1,2\n1,3\n").unwrap();
        assert_eq!(preview(&none, b"", &json!({}), true)["duplicate_rows"], json!({"pairs": [], "total": 0}));
    }

    #[test]
    fn size_and_row_limits_hold() {
        let mut big = String::from("a\n");
        for _ in 0..(MAX_ROWS + 1) {
            big.push_str("x\n");
        }
        assert!(parse(big.as_bytes()).is_err());
        assert!(parse(&vec![b'a'; MAX_FILE_BYTES + 1]).is_err());
    }

    #[test]
    fn excel_files_are_refused_in_plain_words() {
        let e = read_file(std::path::Path::new("/nonexistent/x.xlsx"), true).unwrap_err();
        assert!(e.contains("CSV"));
    }

    #[test]
    fn mapping_builds_one_inputs_object_per_row_and_checks_every_value_first() {
        let c = parse(b"Name,Mail\nAnn Test,ann@example.test\nBo Test,bo@example.test\n").unwrap();
        let inputs = [spec("full_name"), spec("email")];
        let map: BTreeMap<_, _> = [("full_name".to_string(), 1usize), ("email".to_string(), 2)].into();
        let rows = build_rows(&c, &map, &inputs).unwrap();
        assert_eq!(rows[1], json!({"full_name": "Bo Test", "email": "bo@example.test"}));

        // an unmapped input, an unknown column, an extra mapping
        let mut m2 = map.clone();
        m2.remove("email");
        assert!(build_rows(&c, &m2, &inputs).is_err());
        m2.insert("email".into(), 3);
        assert!(build_rows(&c, &m2, &inputs).is_err());
        let mut m3 = map.clone();
        m3.insert("other".into(), 1);
        assert!(build_rows(&c, &m3, &inputs).is_err());
    }

    #[test]
    fn the_preview_suggests_positions_and_carries_the_fingerprint() {
        let bytes = b"id,full_name\n1,Ann Test\n";
        let c = parse(bytes).unwrap();
        let task = json!({"inputs":[{"name":"full_name","type":"text"}]});
        let p = preview(&c, bytes, &task, true);
        assert_eq!(p["suggested"], json!({"full_name": 2}));
        assert_eq!(p["fingerprint"], json!(fingerprint(bytes)));
    }

    #[test]
    fn a_mapping_error_names_the_input_and_position_never_a_first_row_cell() {
        // The box was ticked on a file with no header: the first row's cells are "names", and a position past them is refused.
        let c = parse(b"New Cell\nvalue\n").unwrap();
        let inputs = [spec("n")];
        let map: BTreeMap<_, _> = [("n".to_string(), 2usize)].into();
        let e = build_rows(&c, &map, &inputs).unwrap_err();
        assert!(e.contains("\"n\"") && e.contains("column 2") && !e.contains("New Cell"), "{e}");
        let zero: BTreeMap<_, _> = [("n".to_string(), 0usize)].into();
        assert!(build_rows(&c, &zero, &inputs).is_err());
    }

    #[test]
    fn bad_values_stop_the_run_before_it_starts_and_the_message_holds_no_value() {
        let c = parse(b"n,r\nAnn,Teacher\n,Teacher\nBo,Wizard\n").unwrap();
        let inputs = [spec("n"), InputSpec { name: "r".into(), choices: Some(vec!["Teacher".into()]) }];
        let map = suggest_mapping(&c.header, &inputs);
        let e = build_rows(&c, &map, &inputs).unwrap_err();
        assert!(e.contains("row 2 n is empty") && e.contains("row 3 r is not one of the choices"));
        assert!(!e.contains("Wizard") && !e.contains("Ann"));
    }

    #[test]
    fn the_fingerprint_changes_with_one_byte() {
        assert_ne!(fingerprint(b"a,b\n1,2\n"), fingerprint(b"a,b\n1,3\n"));
        assert_eq!(fingerprint(b"x").len(), 64);
    }

    #[test]
    fn task_inputs_read_names_and_choices() {
        let t = json!({"inputs":[{"name":"a","type":"text"},{"name":"r","type":"choice","choices":["x","y"]}]});
        let i = task_inputs(&t);
        assert_eq!(i[0], spec("a"));
        assert_eq!(i[1].choices, Some(vec!["x".to_string(), "y".to_string()]));
    }

    #[test]
    fn without_a_confirmed_header_the_first_row_is_data_and_never_a_column_name() {
        let c = super::parse(b"Ann Test,ann@example.test\nBo Test,bo@example.test\n", false).unwrap();
        assert_eq!(c.header, vec!["Column 1", "Column 2"]);
        assert_eq!(c.rows.len(), 2);
        assert_eq!(c.rows[0][0], "Ann Test");
        assert!(!c.header.iter().any(|h| h.contains("Ann")));
        // With the header confirmed the same bytes read the first row as names.
        assert_eq!(super::parse(b"Ann Test,ann@example.test\nBo Test,bo@example.test\n", true).unwrap().header[0], "Ann Test");
    }

    #[test]
    fn text_after_a_closing_quote_is_refused_and_spaces_are_not() {
        assert!(parse(b"a,b\n\"x\"y,2\n").unwrap_err().contains("closing quote"));
        assert!(parse(b"a,b\n\"x\" \"y\",2\n").is_err());
        assert_eq!(parse(b"a,b\n\"x\"  ,2\n").unwrap().rows[0][0], "x");
    }

    #[test]
    fn the_row_cap_holds_with_or_without_a_final_newline() {
        let mut body = String::from("a\n");
        for _ in 0..(MAX_ROWS + 1) {
            body.push_str("x\n");
        }
        body.pop();
        assert!(parse(body.as_bytes()).is_err());
        body.truncate(body.len() - 2);
        assert_eq!(parse(body.as_bytes()).unwrap().rows.len(), MAX_ROWS);
    }

    #[test]
    fn invisible_and_direction_characters_are_refused_in_values_and_names() {
        assert!(parse("a\nx\u{200b}y\n".as_bytes()).unwrap_err().contains("row 1"));
        assert!(parse("a\nx\u{202e}y\n".as_bytes()).is_err());
        assert!(parse("a\u{200b},b\n1,2\n".as_bytes()).is_err());
    }

    #[test]
    fn a_link_is_not_followed() {
        let d = std::env::temp_dir().join(format!("companion-csv-link-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("real.csv"), b"a\n1\n").unwrap();
        let _ = std::fs::remove_file(d.join("link.csv"));
        std::os::unix::fs::symlink(d.join("real.csv"), d.join("link.csv")).unwrap();
        assert!(read_file(&d.join("real.csv"), true).is_ok());
        assert!(read_file(&d.join("link.csv"), true).is_err());
    }
}
