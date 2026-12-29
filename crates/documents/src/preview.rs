use crate::formats::{Kind, TABLE_ROWS, csv_rows, notebook_markdown};
use std::time::Duration;

/// A host can show this in its own Markdown renderer. Never execute notebook code.
pub fn preview(kind: Kind, source: &str) -> Result<String, String> {
    match kind {
        Kind::Table(sep) => table(source, sep),
        Kind::Notebook => notebook_markdown(source),
        _ => Ok(source.to_owned()),
    }
}

pub fn diff(before: &str, after: &str) -> String {
    similar::TextDiff::configure()
        .timeout(Duration::from_millis(200))
        .diff_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .to_string()
}

fn table(source: &str, sep: char) -> Result<String, String> {
    let mut rows = csv_rows(source, sep);
    let more = rows.len() > TABLE_ROWS + 1;
    rows.truncate(TABLE_ROWS + 1);
    let width = rows.iter().map(Vec::len).max().unwrap_or_default();
    if width > 64 {
        return Err("Table preview supports up to 64 columns".into());
    }
    for cell in rows.iter_mut().flatten() {
        let mut escaped = String::new();
        for ch in cell.chars() {
            if ch.is_ascii_punctuation() && ch != '"' {
                escaped.push('\\');
            }
            escaped.push(if matches!(ch, '\r' | '\n') { ' ' } else { ch });
        }
        *cell = escaped;
    }
    let mut out = String::new();
    for (i, mut row) in rows.into_iter().enumerate() {
        row.resize_with(width, String::new);
        out.push_str(&format!("| {} |\n", row.join(" | ")));
        if i == 0 {
            out.push_str(&format!("{}|\n", "| --- ".repeat(width)))
        }
    }
    if more {
        out.push_str("\nFirst 2,000 data rows shown.")
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tables_keep_quoted_fields_and_limit_columns() {
        let csv = "\u{feff}a,b\r\n1,\"a,b\n\"\"hi\"\"\"\n2,";
        let result = preview(crate::formats::kind_of("x.CSV").unwrap(), csv).unwrap();
        assert!(result.contains("| 1 | a\\,b \"hi\" |"), "{result}");
        assert!(result.ends_with("| 2 |  |\n"));
        assert!(table(&",".repeat(10000), ',').is_err());
        assert!(table("a\tb\n1\t2", '\t').unwrap().contains("| 1 | 2 |"));
    }

    #[test]
    fn notebook_and_comparison() {
        let json = r##"{"cells":[{"cell_type":"markdown","source":["# Hi"]},{"cell_type":"code","source":"1+1","outputs":[{"data":{"text/plain":["2"]}}]}]}"##;
        assert!(notebook_markdown(json).unwrap().contains("```text\n2"));
        assert!(notebook_markdown("{}").is_err());
        assert!(diff("a\nb\n", "a\nc\n").contains("-b\n+c"));
        assert!(diff("same", "same").is_empty());
    }
}
