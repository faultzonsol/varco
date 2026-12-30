//! Brains and Varco file associations, tabular data and notebooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    /// A table; the separator.
    Table(char),
    Notebook,
    Html,
    Image,
    /// Played in the media pane.
    Video,
    /// Played in the pane too, with no picture.
    Audio,
    /// Rendered a page at a time.
    Pdf,
    /// Opened in this computer's own app; the word for it.
    External(&'static str),
}

impl Kind {
    /// Read as text and shown rendered (the editor stays a click away).
    pub fn rendered(self) -> bool {
        matches!(self, Kind::Markdown | Kind::Table(_) | Kind::Notebook)
    }

    /// Not text: downloaded to this computer to be shown.
    pub fn binary(self) -> bool {
        matches!(
            self,
            Kind::Image | Kind::Video | Kind::Audio | Kind::Pdf | Kind::External(_)
        )
    }

    /// The browser's engine cannot show it: a link to one opens it in a file
    /// tab, or in this computer's app, rather than in a page.
    pub fn beyond_the_browser(self) -> bool {
        matches!(
            self,
            Kind::Video | Kind::Audio | Kind::Pdf | Kind::External(_)
        )
    }
}

/// What a file is, by its extension; `None`: code or text, the editor.
pub fn kind_of(path: &str) -> Option<Kind> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "md" | "markdown" | "mdx" => Kind::Markdown,
        "csv" => Kind::Table(','),
        "tsv" => Kind::Table('\t'),
        "ipynb" => Kind::Notebook,
        "html" | "htm" => Kind::Html,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff" => {
            Kind::Image
        }
        "pdf" => Kind::Pdf,
        "mp3" | "wav" | "ogg" | "oga" | "flac" | "m4a" | "aac" | "opus" | "wma" | "aif"
        | "aiff" | "mka" | "weba" => Kind::Audio,
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "ogv" | "mpg" | "mpeg" | "wmv" | "flv"
        | "3gp" => Kind::Video,
        "doc" | "docx" | "odt" | "rtf" | "pages" => Kind::External("document"),
        "xls" | "xlsx" | "ods" | "numbers" => Kind::External("spreadsheet"),
        "ppt" | "pptx" | "odp" => Kind::External("presentation"),
        "epub" | "mobi" => Kind::External("book"),
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "tbz" | "tbz2" | "txz" | "tzst" => {
            Kind::External("archive")
        }
        "dmg" | "pkg" | "exe" | "msi" | "deb" | "rpm" | "apk" | "appimage" => {
            Kind::External("installer")
        }
        "heic" | "heif" | "avif" | "psd" | "ai" | "eps" | "raw" | "cr2" | "nef" | "dng" => {
            Kind::External("picture")
        }
        "ttf" | "otf" | "woff" | "woff2" => Kind::External("font"),
        "stl" | "glb" | "fbx" | "blend" => Kind::External("3D model"),
        "sqlite" | "db" => Kind::External("database"),
        _ => return None,
    })
}

/// What the file at a web address is, by its path's extension (the query
/// and the fragment left out).
pub fn kind_of_url(url: &str) -> Option<Kind> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let path = path.split_once("://").map_or(path, |(_, rest)| {
        rest.split_once('/').map_or("", |(_, p)| p)
    });
    kind_of(path)
}

/// What a file is, by the type a server gave it; `None` for the ones the
/// browser's engine shows itself (pages, text, pictures).
pub fn kind_of_mime(mime: &str) -> Option<Kind> {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    let (top, sub) = mime.split_once('/').unwrap_or((mime.as_str(), ""));
    Some(match (top, sub) {
        ("application", "pdf") => Kind::Pdf,
        ("audio", _) => Kind::Audio,
        ("video", _) => Kind::Video,
        ("text", "markdown") => Kind::Markdown,
        ("text", "csv") => Kind::Table(','),
        ("text", "tab-separated-values") => Kind::Table('\t'),
        ("text" | "image", _) => return None,
        ("application", sub)
            if sub.contains("wordprocessing") || sub == "msword" || sub == "rtf" =>
        {
            Kind::External("document")
        }
        ("application", sub) if sub.contains("spreadsheet") || sub.contains("excel") => {
            Kind::External("spreadsheet")
        }
        ("application", sub) if sub.contains("presentation") || sub.contains("powerpoint") => {
            Kind::External("presentation")
        }
        (
            "application",
            "zip" | "x-zip-compressed" | "gzip" | "x-gzip" | "x-tar" | "x-7z-compressed"
            | "vnd.rar" | "x-rar-compressed" | "zstd" | "x-xz" | "x-bzip2",
        ) => Kind::External("archive"),
        ("application", "epub+zip") => Kind::External("book"),
        ("font", _) => Kind::External("font"),
        _ => Kind::External("file"),
    })
}

/// The extension a file of `kind` (or of the type `mime`) is known by, for
/// a name that has none: this computer's own app finds it by that.
pub fn extension_for(kind: Kind, mime: Option<&str>) -> Option<&'static str> {
    let mime = mime.map(|m| m.split(';').next().unwrap_or(m).trim().to_ascii_lowercase());
    Some(match (kind, mime.as_deref()) {
        (Kind::Pdf, _) => "pdf",
        (_, Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")) => {
            "docx"
        }
        (_, Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")) => "xlsx",
        (_, Some("application/vnd.openxmlformats-officedocument.presentationml.presentation")) => {
            "pptx"
        }
        (_, Some("application/msword")) => "doc",
        (_, Some("application/vnd.ms-excel")) => "xls",
        (_, Some("application/vnd.ms-powerpoint")) => "ppt",
        (_, Some("application/zip" | "application/x-zip-compressed")) => "zip",
        (_, Some("application/epub+zip")) => "epub",
        (_, Some("audio/mpeg")) => "mp3",
        (_, Some("audio/wav" | "audio/x-wav")) => "wav",
        (_, Some("audio/ogg")) => "ogg",
        (_, Some("video/mp4")) => "mp4",
        (_, Some("video/webm")) => "webm",
        _ => return None,
    })
}

/// A file name for what is at `url`: its last path segment, else `fallback`.
pub fn url_file_name(url: &str, fallback: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let path = path.split_once("://").map_or(path, |(_, rest)| {
        rest.split_once('/').map_or("", |(_, p)| p)
    });
    let last = path.rsplit('/').next().unwrap_or("");
    let last = percent_decode(last);
    let last: String = last
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .collect();
    if last.trim().is_empty() {
        fallback.to_owned()
    } else {
        last
    }
}

pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Most rows a table shows (a log of millions would not lay out).
pub const TABLE_ROWS: usize = 2000;

/// RFC 4180 fields: quotes around a field, `""` for a quote, separators and
/// line breaks inside quotes.
pub fn csv_rows(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c if c == sep => row.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// A notebook (`.ipynb`) as Markdown: its Markdown cells as they are, code
/// cells as code in the notebook's language, their text outputs under them.
pub fn notebook_markdown(json: &str) -> Result<String, String> {
    let nb: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let lang = nb
        .pointer("/metadata/language_info/name")
        .or_else(|| nb.pointer("/metadata/kernelspec/language"))
        .and_then(|v| v.as_str())
        .unwrap_or("python")
        .to_owned();
    let cells = nb
        .get("cells")
        .and_then(|c| c.as_array())
        .ok_or("it has no cells")?;
    let text = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::Array(lines)) => {
            lines.iter().filter_map(|l| l.as_str()).collect::<String>()
        }
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let fence = |body: &str| {
        let ticks = if body.contains("```") { "~~~~" } else { "```" };
        (ticks, body.trim_end().to_owned())
    };
    let mut out = Vec::new();
    for cell in cells {
        let source = text(cell.get("source"));
        match cell.get("cell_type").and_then(|t| t.as_str()) {
            Some("markdown") => out.push(source.trim_end().to_owned()),
            Some("code") => {
                let (ticks, body) = fence(&source);
                out.push(format!("{ticks}{lang}\n{body}\n{ticks}"));
                for output in cell
                    .get("outputs")
                    .and_then(|o| o.as_array())
                    .into_iter()
                    .flatten()
                {
                    let shown = match output.get("output_type").and_then(|t| t.as_str()) {
                        Some("stream") => text(output.get("text")),
                        Some("error") => format!(
                            "{}: {}",
                            output
                                .get("ename")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Error"),
                            output.get("evalue").and_then(|v| v.as_str()).unwrap_or("")
                        ),
                        _ => match output.pointer("/data/text~1plain") {
                            Some(v) => text(Some(v)),
                            None if output.pointer("/data/image~1png").is_some() => {
                                "(a picture: open the notebook in Jupyter to see it)".into()
                            }
                            None => String::new(),
                        },
                    };
                    if !shown.trim().is_empty() {
                        let (ticks, body) = fence(&shown);
                        out.push(format!("{ticks}text\n{body}\n{ticks}"));
                    }
                }
            }
            _ => {
                let (ticks, body) = fence(&source);
                out.push(format!("{ticks}\n{body}\n{ticks}"));
            }
        }
    }
    Ok(out.join("\n\n"))
}

/// As a person counts: `photo 9` before `photo 10`, capitals or not.
pub fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.chars().flat_map(char::to_lowercase).peekable(), b.chars().flat_map(char::to_lowercase).peekable());
    loop {
        let (Some(&p), Some(&q)) = (x.peek(), y.peek()) else {
            return x.peek().is_some().cmp(&y.peek().is_some()).then_with(|| a.cmp(b));
        };
        let order = if p.is_ascii_digit() && q.is_ascii_digit() {
            let (p, q) = (number(&mut x), number(&mut y));
            p.len().cmp(&q.len()).then(p.cmp(&q))
        } else {
            x.next();
            y.next();
            p.cmp(&q)
        };
        if order.is_ne() { return order }
    }
}

fn number(chars: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) { digits.push(digit) }
    digits.trim_start_matches('0').to_owned()
}
