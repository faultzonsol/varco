//! Bookmarks as every browser writes and reads them: an HTML file with a list in it.

use crate::store::Bookmark;

pub fn write(bookmarks: &[Bookmark], folders: &[String]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    let list = |folder: &str| -> String {
        let line = |b: &Bookmark| format!("    <DT><A HREF=\"{}\">{}</A>\n", escape(&b.url), escape(&b.title));
        bookmarks.iter().filter(|b| b.folder == folder).map(line).collect()
    };
    out += &list("");
    for folder in folders {
        out += &format!("    <DT><H3>{}</H3>\n    <DL><p>\n{}    </DL><p>\n", escape(folder), list(folder));
    }
    out + "</DL><p>\n"
}

/// The bookmarks in such a file. A folder in a folder is one named after both; the other browser's
/// bar is no folder.
pub fn read(text: &str) -> Vec<Bookmark> {
    let mut found = Vec::new();
    // The folders one is in, and the one whose list is about to begin.
    let mut inside: Vec<String> = Vec::new();
    let mut next: Option<String> = None;
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('<') {
        let Some((tag, after)) = after.split_once('>') else { break };
        rest = after;
        let name = tag.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        let words = || unescape(after.split('<').next().unwrap_or_default().trim());
        match name.as_str() {
            "h3" => next = Some(if attribute(tag, "personal_toolbar_folder").is_some() { String::new() } else { words() }),
            "dl" => inside.push(next.take().unwrap_or_default()),
            "/dl" => {
                inside.pop();
            }
            "a" => {
                let url = unescape(attribute(tag, "href").unwrap_or_default());
                if ["http://", "https://", "file://"].iter().any(|scheme| url.starts_with(scheme)) {
                    let folder = inside.iter().filter(|name| !name.is_empty()).cloned().collect::<Vec<_>>().join(" / ");
                    found.push(Bookmark { url, title: words(), folder });
                }
            }
            _ => {}
        }
    }
    found
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    // Only ASCII is made small: what is found is at the same place in the tag.
    let at = tag.to_ascii_lowercase().find(&format!("{name}=\""))? + name.len() + 2;
    tag[at..].split('"').next()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(url: &str, title: &str, folder: &str) -> Bookmark {
        Bookmark { url: url.into(), title: title.into(), folder: folder.into() }
    }

    #[test]
    fn what_is_written_is_read_again() {
        let bookmarks = vec![bookmark("https://a.org/?x=1&y=\"2\"", "A <b> & \"c\"", ""), bookmark("https://b.org/", "Bè", "R&D"), bookmark("https://c.org/", "C", "R&D")];
        assert_eq!(read(&write(&bookmarks, &["R&D".into()])), bookmarks);
    }

    #[test]
    fn another_browsers_file() {
        let file = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<H1>Bookmarks</H1>
<DL><p>
  <DT><H3 ADD_DATE="1" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
  <DL><p>
    <DT><A HREF="https://a.org/" ADD_DATE="2" ICON="data:image/png;base64,xx">A&#39;s</A>
    <DT><H3>Recipes</H3>
    <DL><p>
      <DT><H3>Bread</H3>
      <DL><p><DT><A HREF="https://b.org/">Rye</A></DL><p>
      <DT><A HREF="https://c.org/">Soup</A>
    </DL><p>
    <DT><A HREF="javascript:alert(1)">No</A>
  </DL><p>
  <DT><A HREF="https://d.org/">D</A>
</DL><p>"#;
        let expected = [bookmark("https://a.org/", "A's", ""), bookmark("https://b.org/", "Rye", "Recipes / Bread"), bookmark("https://c.org/", "Soup", "Recipes"), bookmark("https://d.org/", "D", "")];
        assert_eq!(read(file), expected);
    }
}
