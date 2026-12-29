//! Incremental `text/event-stream` parser (the WHATWG rules that matter
//! here): lines end in LF, CRLF or CR, possibly split across chunks (CRLF
//! too); `:` lines are comments; `data:` lines accumulate, joined by `\n`;
//! a blank line dispatches. `id`/`retry` are ignored (hq sends neither).

/// One dispatched event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseMessage {
    /// The `event:` name, if the server sent one.
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes of the line being received (not yet terminated).
    line: Vec<u8>,
    data: String,
    has_data: bool,
    event: Option<String>,
    /// The last chunk ended in CR: a leading LF in the next one is part of
    /// the same CRLF.
    skip_lf: bool,
    started: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds bytes; returns the events completed by them, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseMessage> {
        let mut out = Vec::new();
        let mut rest = chunk;
        if self.skip_lf && !rest.is_empty() {
            if rest[0] == b'\n' {
                rest = &rest[1..];
            }
            self.skip_lf = false;
        }
        while let Some(i) = rest.iter().position(|&b| b == b'\n' || b == b'\r') {
            let cr = rest[i] == b'\r';
            let line = if self.line.is_empty() {
                self.end_line(&rest[..i], &mut out);
                None
            } else {
                self.line.extend_from_slice(&rest[..i]);
                Some(std::mem::take(&mut self.line))
            };
            if let Some(mut buf) = line {
                self.end_line(&buf, &mut out);
                buf.clear();
                self.line = buf; // keep the allocation
            }
            rest = &rest[i + 1..];
            if cr {
                match rest.first() {
                    Some(b'\n') => rest = &rest[1..],
                    None => self.skip_lf = true,
                    Some(_) => {}
                }
            }
        }
        self.line.extend_from_slice(rest);
        out
    }

    /// Bytes held for an unterminated line.
    pub fn pending(&self) -> usize {
        self.line.len()
    }

    fn end_line(&mut self, mut line: &[u8], out: &mut Vec<SseMessage>) {
        if !self.started {
            self.started = true;
            line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
        }
        if line.is_empty() {
            if self.has_data {
                out.push(SseMessage {
                    event: self.event.take(),
                    data: std::mem::take(&mut self.data),
                });
            }
            self.has_data = false;
            self.event = None;
            return;
        }
        if line[0] == b':' {
            return; // comment (`: open`, `: beat`)
        }
        let (name, value) = match line.iter().position(|&b| b == b':') {
            Some(i) => {
                let v = &line[i + 1..];
                (&line[..i], v.strip_prefix(b" ").unwrap_or(v))
            }
            None => (line, &[][..]),
        };
        match name {
            b"data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(&String::from_utf8_lossy(value));
                self.has_data = true;
            }
            b"event" => self.event = Some(String::from_utf8_lossy(value).into_owned()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(msgs: &[SseMessage]) -> Vec<&str> {
        msgs.iter().map(|m| m.data.as_str()).collect()
    }

    /// Feeds `input` split at every possible pair of cut points and checks the
    /// result never depends on chunking.
    fn all_splits(input: &[u8]) -> Vec<SseMessage> {
        let whole = SseParser::new().push(input);
        for i in 0..=input.len() {
            for j in i..=input.len() {
                let mut p = SseParser::new();
                let mut got = p.push(&input[..i]);
                got.extend(p.push(&input[i..j]));
                got.extend(p.push(&input[j..]));
                assert_eq!(got, whole, "split at {i},{j}");
            }
        }
        whole
    }

    #[test]
    fn comments_and_data() {
        let input = b": open\n\n: beat\n\ndata: {\"type\":\"run\"}\n\ndata:{\"x\":1}\n\n";
        let got = all_splits(input);
        assert_eq!(data(&got), vec!["{\"type\":\"run\"}", "{\"x\":1}"]);
    }

    #[test]
    fn crlf_and_cr_line_endings() {
        let got = all_splits(b": c\r\n\r\ndata: a\r\n\r\ndata: b\r\rdata: c\n\r\n");
        assert_eq!(data(&got), vec!["a", "b", "c"]);
    }

    #[test]
    fn multi_line_data_and_event_names() {
        let got = all_splits(b"event: ping\ndata: one\ndata:two\ndata\n\ndata: x\n\n");
        assert_eq!(
            got[0],
            SseMessage {
                event: Some("ping".into()),
                data: "one\ntwo\n".into()
            }
        );
        assert_eq!(
            got[1],
            SseMessage {
                event: None,
                data: "x".into()
            }
        );
    }

    #[test]
    fn blank_lines_without_data_dispatch_nothing() {
        assert!(
            SseParser::new()
                .push(b"\n\n\nevent: x\n\n: c\n\n")
                .is_empty()
        );
        // `data:` with an empty value still dispatches an empty payload.
        assert_eq!(data(&SseParser::new().push(b"data:\n\n")), vec![""]);
    }

    #[test]
    fn utf8_split_inside_a_character() {
        let input = "data: perché — ok\n\n".as_bytes();
        let got = all_splits(input);
        assert_eq!(data(&got), vec!["perché — ok"]);
    }

    #[test]
    fn unterminated_event_waits() {
        let mut p = SseParser::new();
        assert!(p.push(b"data: partial").is_empty());
        assert_eq!(p.pending(), 13);
        assert!(p.push(b"\n").is_empty());
        assert_eq!(data(&p.push(b"\n")), vec!["partial"]);
    }

    #[test]
    fn bom_is_ignored() {
        assert_eq!(
            data(&SseParser::new().push(b"\xEF\xBB\xBFdata: a\n\n")),
            vec!["a"]
        );
    }

    #[test]
    fn captured_stream_fixture() {
        let raw = include_bytes!("../tests/fixtures/stream.sse");
        let got = SseParser::new().push(raw);
        assert_eq!(got.len(), 3);
        for i in 0..=raw.len() {
            let mut p = SseParser::new();
            let mut split = p.push(&raw[..i]);
            split.extend(p.push(&raw[i..]));
            assert_eq!(split, got, "split at {i}");
        }
        let mut p = SseParser::new();
        let bytewise: Vec<_> = raw
            .iter()
            .flat_map(|b| p.push(std::slice::from_ref(b)))
            .collect();
        assert_eq!(bytewise, got);
        for m in &got {
            serde_json::from_str::<serde_json::Value>(&m.data).expect("each payload is JSON");
        }
    }
}
