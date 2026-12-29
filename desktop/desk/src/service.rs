//! Translate hq responses into searchable rows. The client owns the wire format.
use serde_json::json;
use varco_hq::{Client, Config, MailSnapshot, Me, ProjectSave};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Page {
    Projects,
    Tasks,
    Mail,
    Board,
    Questions,
    Automations,
    Servers,
    Commits,
    Pinned,
    Security,
}

impl Page {
    pub fn all(me: &Me) -> Vec<Self> {
        use Page::*;
        let mut pages = vec![Projects, Tasks];
        if me.has_plugin("mail") {
            pages.push(Mail)
        }
        pages.extend([Board, Questions, Servers]);
        for (page, plugin) in [
            (Automations, "schedules"),
            (Commits, "git"),
            (Pinned, "bots"),
        ] {
            if me.has_plugin(plugin) {
                pages.push(page)
            }
        }
        if me.has_plugin("security") && me.scopes.iter().any(|s| s == "admin") {
            pages.push(Security)
        }
        pages
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Tasks => "Tasks",
            Self::Mail => "Mail",
            Self::Board => "Board",
            Self::Questions => "Questions",
            Self::Automations => "Automations",
            Self::Servers => "Servers",
            Self::Commits => "Commits",
            Self::Pinned => "Pinned chats",
            Self::Security => "Security",
        }
    }
}

#[derive(Clone)]
pub enum Action {
    Load,
    Project(String, String),
    NewTask(String, String),
    Status(u64, String),
    Detail(u64),
    Mail(serde_json::Value),
    Send(varco_hq::MailDraft),
    Undo(String),
}

pub enum Subject {
    Project(String),
    Task(u64, String),
    Thread(String, bool, bool, bool),
    Other,
}

pub struct Row {
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub subject: Subject,
}

impl Row {
    fn new(title: String, subtitle: String, text: String) -> Self {
        Self {
            title,
            subtitle,
            text,
            subject: Subject::Other,
        }
    }
    pub fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.title, &self.subtitle, &self.text]
                .iter()
                .any(|s| s.to_lowercase().contains(query))
    }
}

#[derive(Default)]
pub struct Data {
    pub rows: Vec<Row>,
    pub senders: Vec<(String, String)>,
    pub held: Option<String>,
    pub pages: Vec<Page>,
    pub account: String,
}

impl Data {
    fn mail(&mut self, snapshot: MailSnapshot) {
        self.held = snapshot.last_held;
        self.senders = snapshot
            .mailboxes
            .iter()
            .filter(|m| m.can_send)
            .map(|m| (m.id.clone(), m.address.clone()))
            .collect();
        for t in snapshot.threads {
            let from = t.last().map(|m| m.from.label()).unwrap_or("Draft");
            let title = format!(
                "{}{}{}",
                if t.unread { "●  " } else { "" },
                if t.starred { "★  " } else { "" },
                t.subject
            );
            let subtitle = format!("{from}  ·  {}", t.folder);
            let mailbox = snapshot
                .mailboxes
                .iter()
                .find(|m| m.id == t.mailbox_id)
                .map(|m| m.address.as_str())
                .unwrap_or_default();
            let mut text = format!("Mailbox  {mailbox}\n");
            for m in t.messages {
                text.push_str(&format!(
                    "\n{}  <{}>\n{}\n",
                    m.from.label(),
                    m.from.email,
                    m.body
                ));
            }
            if let Some(draft) = t.draft {
                text.push_str(&format!("\nDraft\n{}", draft.body))
            }
            self.rows.push(Row {
                title,
                subtitle,
                text,
                subject: Subject::Thread(t.id, t.unread, t.starred, t.folder == "archive"),
            });
        }
    }
}

// Desk requests full snapshots without a cached ETag.
fn snapshot<T>(response: varco_hq::Result<varco_hq::New<T>>) -> Result<T, String> {
    response
        .map_err(message)?
        .map(|(data, _)| data)
        .ok_or_else(|| "No data returned by hq. Refresh this view.".into())
}

pub fn client(config: Config) -> Result<Client, String> {
    let url = url::Url::parse(&config.url).map_err(|_| "Invalid hq address")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || config.token.trim().is_empty()
    {
        return Err("Use an HTTPS address and an hq token. HTTP is for local testing only.".into());
    }
    Client::new(config).map_err(|_| "Could not initialize hq".into())
}

pub async fn fetch(
    hq: Client,
    page: Page,
    project: Option<String>,
    action: Action,
) -> Result<Data, String> {
    let me = hq.me().await.map_err(message)?;
    let mut data = Data {
        account: me.name.clone(),
        pages: Page::all(&me),
        ..Default::default()
    };
    if !data.pages.contains(&page) {
        return Ok(data);
    }
    use Page::*;
    match page {
        Projects => {
            if let Action::Project(slug, name) = action {
                // The API is an upsert. Check all projects again after the form was filled.
                if hq
                    .projects()
                    .await
                    .map_err(message)?
                    .iter()
                    .any(|p| p.slug.eq_ignore_ascii_case(&slug))
                {
                    return Err("This project already exists. Choose another slug.".into());
                }
                hq.save_project(
                    &slug,
                    &ProjectSave {
                        name: Some(name),
                        ..Default::default()
                    },
                )
                .await
                .map_err(message)?;
            }
            for p in hq.projects().await.map_err(message)? {
                let subtitle = p.tagline.unwrap_or_else(|| p.status.clone());
                let text = format!("{}\n\n{}", p.status, p.summary.unwrap_or_default());
                data.rows.push(Row {
                    title: p.name,
                    subtitle,
                    text,
                    subject: Subject::Project(p.slug),
                });
            }
        }
        Tasks => {
            match action {
                Action::NewTask(slug, title) => {
                    hq.create_task(&slug, &title).await.map_err(message)?;
                }
                Action::Status(id, status) => {
                    hq.update_item(id, &json!({"status":status}))
                        .await
                        .map_err(message)?;
                }
                Action::Detail(id) => {
                    let detail = hq.item(id).await.map_err(message)?;
                    let mut text = detail.body;
                    if !detail.item.done_means.is_empty() {
                        text.push_str(&format!(
                            "\n\nCompletion criteria\n{}",
                            detail.item.done_means
                        ))
                    }
                    for child in detail.children {
                        text.push_str(&format!("\n• {}  ·  {}", child.title, child.status))
                    }
                    data.rows
                        .push(Row::new(detail.item.title, detail.item.status, text));
                    return Ok(data);
                }
                _ => {}
            }
            let items = if let Some(slug) = project {
                hq.open_items(&slug).await
            } else {
                hq.items_in(
                    &["needs_you", "wip", "waiting", "review", "todo", "backlog"],
                    1000,
                )
                .await
            }
            .map_err(message)?;
            for item in items {
                let subtitle = format!(
                    "{}  ·  {}  ·  P{}",
                    item.project, item.status, item.priority
                );
                data.rows.push(Row {
                    title: item.title,
                    subtitle,
                    text: item.done_means,
                    subject: Subject::Task(item.id, item.status),
                });
            }
        }
        Mail => data.mail(
            match action {
                Action::Mail(change) => hq.mail_act(&change).await,
                Action::Undo(id) => hq.mail_undo(&id).await,
                Action::Send(draft) => hq.mail_send(&draft, None, None).await,
                _ => Ok(snapshot(hq.mail(None).await)?),
            }
            .map_err(message)?,
        ),
        Board => {
            for r in snapshot(hq.board(None).await)?.runs {
                data.rows.push(Row::new(
                    r.run.title,
                    format!("{}  ·  {}", r.column, r.run.agent),
                    r.run.brief,
                ));
            }
        }
        Questions => {
            for ask in hq.asks().await.map_err(message)? {
                let mut body = ask
                    .questions
                    .into_iter()
                    .map(|q| q.question)
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if let Some(plan) = ask.plan {
                    body = format!(
                        "{}\n{}",
                        plan.summary.unwrap_or_default(),
                        plan.steps.join("\n")
                    )
                }
                data.rows.push(Row::new(
                    ask.run_title.unwrap_or("Question".into()),
                    ask.project.unwrap_or_default(),
                    body,
                ));
            }
        }
        Servers => {
            for r in hq.runners().await.map_err(message)? {
                data.rows.push(Row::new(
                    r.name,
                    if r.online { "Online" } else { "Offline" }.into(),
                    r.profile.summary,
                ));
            }
        }
        Automations => {
            for a in hq.schedules().await.map_err(message)? {
                data.rows.push(Row::new(
                    a.name,
                    if a.enabled { "Enabled" } else { "Paused" }.into(),
                    a.brief,
                ));
            }
        }
        Commits => {
            for c in hq.git_commits(None, 0, 100).await.map_err(message)?.commits {
                data.rows.push(Row::new(c.subject, c.project, c.author));
            }
        }
        Pinned => {
            for b in hq.bots().await.map_err(message)? {
                data.rows
                    .push(Row::new(b.name, b.project.unwrap_or_default(), b.purpose));
            }
        }
        Security => {
            for f in snapshot(hq.security(None).await)?.findings {
                data.rows.push(Row::new(f.title, f.severity, f.r#where));
            }
        }
    }
    Ok(data)
}

fn message(e: varco_hq::Error) -> String {
    match e.status() {
        Some(401) => "Sign in again with a valid hq token.".into(),
        Some(403) => "Your account does not have permission for this action.".into(),
        Some(status) => format!("hq returned {status}. Refresh to check the latest state."),
        None => "Could not read the hq response. Check your connection and refresh.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visibility_follows_hq() {
        let mut me = Me {
            plugins: Some(vec!["mail".into(), "security".into()]),
            ..Default::default()
        };
        assert!(Page::all(&me).contains(&Page::Mail));
        assert!(!Page::all(&me).contains(&Page::Security));
        assert!(!Page::all(&me).contains(&Page::Automations));
        me.scopes.push("admin".into());
        assert!(Page::all(&me).contains(&Page::Security));
    }

    #[test]
    fn config_rejects_plaintext_remote_and_inline_logins() {
        for url in [
            "http://remote.test",
            "file:///tmp",
            "https://user@hq.test",
            "https://a.example?b",
        ] {
            assert!(client(Config::new(url, "demo")).is_err());
        }
    }

    #[test]
    fn search_mail_and_limit_sender_choices() {
        let mut data = Data::default();
        data.mail(serde_json::from_value(json!({
            "mailboxes":[{"id":"a","address":"team@example.test","canSend":true},{"id":"b","canSend":false}],
            "threads":[{"id":"1","mailboxId":"a","subject":"Lunch","folder":"archive","starred":true,
                "messages":[{"body":"Champignons","from":{"email":"kitchen@example.test"}}]}],
            "lastHeld":"held"
        })).unwrap());
        assert_eq!(data.senders.len(), 1);
        assert!(data.rows[0].matches("champignons"));
        assert!(matches!(
            data.rows[0].subject,
            Subject::Thread(_, false, true, true)
        ));
        assert_eq!(data.held.as_deref(), Some("held"));
    }

    #[test]
    #[ignore = "requires a disposable local hq from scripts/demo-seed.ts with the mail plugin"]
    fn demo_server() {
        let port = std::env::var("VARCO_TEST_HQ_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let hq = client(Config::new(
                format!("http://127.0.0.1:{port}"),
                "synthetic-test-varco-session",
            ))
            .unwrap();
            let slug = format!("varco-test-{}", std::process::id());
            let data = fetch(
                hq.clone(),
                Page::Projects,
                None,
                Action::Project(slug.clone(), "Integration".into()),
            )
            .await
            .unwrap();
            assert!(
                data.rows
                    .iter()
                    .any(|row| matches!(&row.subject, Subject::Project(s) if *s==slug))
            );
            let task = Action::NewTask(slug.clone(), "Try Desk".into());
            let data = fetch(hq.clone(), Page::Tasks, Some(slug.clone()), task)
                .await
                .unwrap();
            let Subject::Task(id, _) = data.rows[0].subject else {
                panic!("missing task")
            };
            let data = fetch(
                hq.clone(),
                Page::Tasks,
                Some(slug),
                Action::Status(id, "wip".into()),
            )
            .await
            .unwrap();
            assert!(matches!(&data.rows[0].subject,Subject::Task(_,s) if s=="wip"));
            let data = fetch(hq.clone(), Page::Tasks, None, Action::Detail(id))
                .await
                .unwrap();
            assert_eq!(data.rows[0].title, "Try Desk");
            for page in [Page::Mail, Page::Board, Page::Servers, Page::Questions] {
                assert!(
                    fetch(hq.clone(), page, None, Action::Load)
                        .await
                        .unwrap()
                        .pages
                        .contains(&page)
                );
            }
        });
    }
}
