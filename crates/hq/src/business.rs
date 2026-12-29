//! Brains for companies (`/api/business`, the `business` plugin; hq note
//! `decisions/2026-12-12-brains-for-companies`): the same hq with a profile
//! for a company next to the coding one. A department is an hq project, its
//! assistant a bot on it that answers in Italian and only reads; people are
//! keys limited to their departments. The desktop and the phone read the
//! company from here; their views come after the web's.

use serde::Deserialize;
use serde_json::json;

use crate::client::{Client, encode_component};
use crate::error::Result;
use crate::models::{Me, RunId, Timestamp};

/// The company as the signed-in person reaches it (`GET /api/business`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Company {
    pub name: String,
    pub admin: bool,
    /// Only the departments this person belongs to (all of them for an admin).
    pub departments: Vec<Department>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Department {
    /// Its project's slug.
    pub slug: String,
    pub name: String,
    /// One plain line: what its assistant does.
    pub purpose: String,
    /// An emoji.
    pub picture: String,
    pub open_tasks: u32,
    pub documents: u32,
    pub assistant: Option<DepartmentAssistant>,
}

/// A department's assistant: a bot (`crate::Bot`) seen from the company page.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentAssistant {
    /// The bot's slug, for `Client::bot_chat` and `POST /api/bots/<slug>/chat`.
    pub slug: String,
    pub name: String,
    pub picture: String,
    /// new | idle | working | asking | paused.
    pub state: String,
    /// The state in plain Italian ("Pronto", "Sta rispondendo"…).
    pub line: String,
    pub needs_you: u32,
    /// This person's open chat with it (an admin: its Home Chat).
    pub chat: Option<RunId>,
    pub active_at: Option<Timestamp>,
}

/// One department's tasks, documents and log (`GET /api/business/departments/<slug>`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentView {
    pub slug: String,
    pub name: String,
    pub purpose: String,
    pub picture: String,
    pub tasks: Vec<DepartmentTask>,
    pub documents: Vec<DepartmentDoc>,
    /// The files uploaded to it (PDF, DOCX…), searched by its assistant.
    pub files: Vec<DepartmentFile>,
    pub log: Vec<DepartmentLogEntry>,
}

/// A file uploaded to a department (`files` of [`DepartmentView`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentFile {
    pub id: i64,
    pub name: String,
    pub size: u64,
    pub uploaded_by: String,
    /// The passages the documents engine made of it.
    pub passages: Option<i64>,
    pub error: Option<String>,
    /// pronto | in lettura | salvato | errore.
    pub state: String,
    pub created_at: Option<Timestamp>,
}

/// A person's conversation with a department's assistant
/// (`GET /api/business/departments/<slug>/chat`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssistantChat {
    /// The assistants have a model to answer with (`BRAINS_LLM_URL`).
    pub engine: bool,
    pub model: Option<String>,
    pub chat: i64,
    pub messages: Vec<AssistantMessage>,
    /// A question is waiting for its answer.
    pub busy: bool,
}

/// One message of an [`AssistantChat`]: the person's question or the answer
/// with the passages it was given (`sources`, the ones it cites marked).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AssistantMessage {
    pub id: i64,
    /// user | assistant | system (a new conversation starts).
    pub role: String,
    pub text: String,
    pub sources: Vec<AnswerSource>,
    /// waiting | done | failed.
    pub status: String,
    pub error: Option<String>,
    /// The task the answer opened, if it opened one.
    pub item: Option<i64>,
    pub model: Option<String>,
    /// How long the answer took.
    pub ms: Option<i64>,
    pub created_at: Option<String>,
}

/// A passage an answer was given: `[n]` in its text when `cited`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AnswerSource {
    pub n: u32,
    pub title: String,
    pub section: String,
    pub cited: bool,
}

/// A person of the company (`GET /api/business/people`, admins).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CompanyPerson {
    pub name: String,
    pub admin: bool,
    /// amministratore | responsabile | dipendente.
    pub role: String,
    pub departments: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentTask {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub priority: i64,
    pub created_by: String,
    pub updated_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentDoc {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub updated_at: Option<Timestamp>,
}

/// Who did what, in plain Italian ("Assistente Magazzino per Giulia Bianchi",
/// "ha aperto l'attività «…»").
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepartmentLogEntry {
    pub id: i64,
    pub ts: Option<Timestamp>,
    pub who: String,
    pub what: String,
}

impl DepartmentTask {
    /// Its status in the company page's words (`STATUS`, web/pages/Company.tsx).
    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "backlog" => "Da fare, più avanti",
            "wip" => "In corso",
            "needs_you" => "Serve una risposta",
            "waiting" => "In attesa",
            "review" => "Da controllare",
            "done" => "Fatto",
            "dropped" => "Annullato",
            _ => "Da fare",
        }
    }

    pub fn priority_label(&self) -> &'static str {
        match self.priority {
            0 => "Urgente",
            1 => "Alta",
            2 => "Normale",
            _ => "Bassa",
        }
    }

    /// Nothing is left to do on it.
    pub fn closed(&self) -> bool {
        matches!(self.status.as_str(), "done" | "dropped")
    }
}

impl DepartmentFile {
    /// "1,2 MB", "48 kB".
    pub fn size_label(&self) -> String {
        if self.size >= 1_000_000 {
            format!("{:.1} MB", self.size as f64 / 1_000_000.0).replace('.', ",")
        } else {
            format!("{} kB", (self.size / 1000).max(1))
        }
    }
}

impl Me {
    /// This hq is a company's (the `business` plugin is on). Unlike
    /// [`Me::has_plugin`], an hq without a plugin list is not one.
    pub fn business(&self) -> bool {
        self.plugins
            .as_ref()
            .is_some_and(|on| on.iter().any(|p| p == "business"))
    }
}

fn department_path(slug: &str, rest: &str) -> String {
    format!("/api/business/departments/{}{rest}", encode_component(slug))
}

impl Client {
    /// `GET /api/business`: the company and the departments this person reaches.
    pub async fn company(&self) -> Result<Company> {
        self.get("/api/business", &[]).await
    }

    /// `GET /api/business/departments/<slug>`.
    pub async fn department(&self, slug: &str) -> Result<DepartmentView> {
        self.get(&department_path(slug, ""), &[]).await
    }

    /// `POST /api/business/departments/<slug>/files`: a document for its
    /// assistant to read (PDF, Word or Markdown; hq refuses the rest).
    pub async fn upload_document(
        &self,
        slug: &str,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<DepartmentFile> {
        self.upload(&department_path(slug, "/files"), name, None, bytes)
            .await
    }

    /// `GET /api/business/departments/<slug>/chat`: this person's current
    /// conversation with the department's assistant.
    pub async fn assistant_chat(&self, slug: &str) -> Result<AssistantChat> {
        self.get(&department_path(slug, "/chat"), &[]).await
    }

    /// `POST /api/business/departments/<slug>/chat`: a question to its
    /// assistant, answered in the background (poll [`Client::assistant_chat`]).
    pub async fn ask_assistant(&self, slug: &str, text: &str) -> Result<AssistantChat> {
        self.post(&department_path(slug, "/chat"), &json!({ "text": text }))
            .await
    }

    /// `POST /api/business/departments/<slug>/chat/new`: a new conversation.
    pub async fn new_assistant_chat(&self, slug: &str) -> Result<AssistantChat> {
        self.post(&department_path(slug, "/chat/new"), &json!({}))
            .await
    }

    /// `GET /api/business/people` (admins): everyone with a key.
    pub async fn company_people(&self) -> Result<Vec<CompanyPerson>> {
        self.get("/api/business/people", &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn company_from_hq() {
        // An invented company.
        let c: Company = serde_json::from_value(json!({
            "name": "Ferramenta Rossi Srl", "admin": false,
            "departments": [{
                "slug": "magazzino", "name": "Magazzino", "purpose": "Giacenze e spedizioni.", "picture": "📦",
                "open_tasks": 3, "documents": 2,
                "assistant": { "slug": "assistente-magazzino", "name": "Assistente Magazzino", "picture": "📦",
                    "state": "idle", "line": "Pronto", "needs_you": 0, "chat": 12,
                    "active_at": "2026-12-12T12:13:31.104Z" }
            }, { "slug": "officina", "name": "Officina", "assistant": null }]
        }))
        .unwrap();
        let a = c.departments[0].assistant.as_ref().unwrap();
        assert_eq!(
            (a.slug.as_str(), a.chat),
            ("assistente-magazzino", Some(12))
        );
        assert!(c.departments[1].assistant.is_none());
        let v: DepartmentView = serde_json::from_value(json!({
            "slug": "magazzino", "name": "Magazzino", "tasks": [{ "id": 3, "title": "Riordinare viti", "status": "todo", "priority": 2, "type": "task", "created_by": "Giulia Bianchi", "updated_at": "2026-12-12T12:13:48.000Z" }],
            "documents": [], "log": [{ "id": 42, "ts": "2026-12-12T12:13:48.211Z", "who": "Assistente Magazzino per Giulia Bianchi", "what": "ha aperto l'attività «Riordinare viti»", "kind": "item" }]
        }))
        .unwrap();
        assert_eq!(
            (v.tasks[0].id, v.log[0].who.as_str()),
            (3, "Assistente Magazzino per Giulia Bianchi")
        );
    }

    #[test]
    fn assistant_chat_from_hq() {
        // An invented answer with its sources, as businesschat.ts stores it.
        let c: AssistantChat = serde_json::from_value(json!({
            "engine": true, "model": "qwen3-8b", "chat": 1, "busy": false,
            "messages": [
                { "id": 1, "role": "user", "text": "Quante viti M6 abbiamo?", "sources": [], "status": "done", "error": null, "item": null, "model": null, "ms": null, "created_at": "2026-12-12 10:00:00" },
                { "id": 2, "role": "assistant", "text": "Ne abbiamo 1.200 [1].", "status": "done", "error": null, "item": 7, "model": "qwen3-8b", "ms": 2100, "created_at": "2026-12-12 10:00:03",
                  "sources": [{ "n": 1, "title": "Giacenze dicembre", "section": "Viteria", "cited": true }] }
            ]
        }))
        .unwrap();
        let a = &c.messages[1];
        assert_eq!((a.item, a.ms, a.sources[0].cited), (Some(7), Some(2100), true));
        assert_eq!(a.sources[0].section, "Viteria");
        let p: Vec<CompanyPerson> = serde_json::from_value(json!([
            { "name": "Giulia Bianchi", "admin": false, "role": "dipendente", "departments": ["magazzino"] }
        ]))
        .unwrap();
        assert_eq!(p[0].departments, ["magazzino"]);
    }

    #[test]
    fn business_only_when_the_plugin_is_listed() {
        let me = |plugins: serde_json::Value| -> Me {
            serde_json::from_value(json!({ "name": "x", "scopes": ["read"], "plugins": plugins }))
                .unwrap()
        };
        assert!(me(json!(["mail", "business"])).business());
        assert!(!me(json!(["mail"])).business());
        assert!(!me(serde_json::Value::Null).business());
    }
}
