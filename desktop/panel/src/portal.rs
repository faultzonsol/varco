//! What programs in a box, and browsers, ask of the desktop through its portal: a file, the screen, the
//! light or dark setting. xdg-desktop-portal hears them and asks here. Files answers for files; the
//! screen goes through the interface of niri that GNOME has too, once the person chose what to show.
use std::{collections::HashMap, ffi::OsStr, io::Read as _, os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}, process::{Child, Stdio}, sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, Ordering}}};
use zbus::{blocking::{Connection, Proxy, connection::Builder}, object_server::ObjectServer, zvariant::{OwnedObjectPath, OwnedValue, Value}};

use crate::ask::{Ask, Source};

pub const PATH: &str = "/org/freedesktop/portal/desktop";
const NAME: &str = "org.freedesktop.impl.portal.desktop.varco";
const LOOK: &str = "org.freedesktop.appearance";
const CAST: &str = "org.gnome.Mutter.ScreenCast";

type Options = HashMap<String, OwnedValue>;
/// 0 is done, 1 the person said no, 2 it did not work.
type Answer = (u32, Options);

fn no(why: u32) -> Answer { (why, HashMap::new()) }

fn take<T: TryFrom<OwnedValue>>(options: &mut Options, name: &str) -> Option<T> { T::try_from(options.remove(name)?).ok() }

fn owned<'a>(value: impl Into<Value<'a>>) -> OwnedValue { value.into().try_to_owned().expect("No file descriptor is in it") }

/// Work that waits for the person, away from the thread that answers the bus.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tell, told) = async_channel::bounded(1);
    std::thread::spawn(move || { let _ = tell.try_send(work()); });
    told.recv().await.ok()
}

struct Settings(Arc<AtomicBool>);

pub fn look(dark: bool) -> OwnedValue { OwnedValue::from(if dark { 1u32 } else { 2 }) }

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        if (namespace, key) == (LOOK, "color-scheme") { Ok(look(self.0.load(Ordering::Relaxed))) }
        else { Err(zbus::fdo::Error::Failed("Requested setting not found".into())) }
    }

    fn read_all(&self, namespaces: Vec<String>) -> HashMap<&str, HashMap<&str, OwnedValue>> {
        let wanted = namespaces.is_empty() || namespaces.iter().any(|name| name.is_empty() || name == LOOK || name.strip_suffix('*').is_some_and(|start| LOOK.starts_with(start)));
        if wanted { HashMap::from([(LOOK, HashMap::from([("color-scheme", look(self.0.load(Ordering::Relaxed)))]))]) } else { HashMap::new() }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 2 }
}

/// A question that is open: the program may take it back.
struct Request(Arc<Mutex<Option<Child>>>);

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        if let Some(window) = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() { let _ = window.kill(); }
    }
}

struct Files;

/// As a `file:` address, every byte that is not plain in it escaped.
fn address(path: &Path) -> String {
    let mut text = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(byte) { text.push(*byte as char) } else { text += &format!("%{byte:02X}") }
    }
    text
}

fn folder(options: &mut Options, name: &str) -> Option<PathBuf> {
    let mut bytes = take::<Vec<u8>>(options, name)?;
    // The portal ends a path as C does.
    while bytes.last() == Some(&0) { bytes.pop(); }
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes))).filter(|path| path.is_absolute())
}

impl Files {
    async fn choose(server: &ObjectServer, handle: OwnedObjectPath, args: Vec<std::ffi::OsString>) -> Option<Vec<PathBuf>> {
        let window = Arc::new(Mutex::new(None));
        let _ = server.at(&handle, Request(window.clone())).await;
        let chosen = apart(move || {
            let mut child = varco_documents::choose::program("varco-files").args(args).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
            let mut answer = child.stdout.take()?;
            *window.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
            let mut names = Vec::new();
            let read = answer.read_to_end(&mut names);
            // It is over, or about to be.
            if let Some(mut child) = window.lock().unwrap_or_else(PoisonError::into_inner).take() { let _ = child.wait(); }
            read.ok()?;
            Some(names.split(|byte| *byte == 0).filter(|name| !name.is_empty()).map(|name| PathBuf::from(OsStr::from_bytes(name))).collect::<Vec<_>>())
        }).await.flatten();
        let _ = server.remove::<Request, _>(&handle).await;
        chosen
    }

    fn answer(chosen: Option<Vec<PathBuf>>) -> Answer {
        match chosen {
            None => no(2),
            Some(paths) if paths.is_empty() => no(1),
            Some(paths) => (0, HashMap::from([("uris".into(), owned(paths.iter().map(|path| address(path)).collect::<Vec<_>>()))])),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Files {
    async fn open_file(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, _app: String, _window: String, _title: String, mut options: Options) -> Answer {
        let what = if take(&mut options, "directory").unwrap_or(false) { "--choose-folder" } else if take(&mut options, "multiple").unwrap_or(false) { "--choose-files" } else { "--choose-file" };
        let mut args = vec![what.into(), "--".into()];
        args.extend(folder(&mut options, "current_folder").map(Into::into));
        Self::answer(Self::choose(server, handle, args).await)
    }

    async fn save_file(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, _app: String, _window: String, _title: String, mut options: Options) -> Answer {
        let now = folder(&mut options, "current_file");
        let name = now.as_ref().and_then(|path| path.file_name()).map(ToOwned::to_owned).or_else(|| take::<String>(&mut options, "current_name").map(Into::into)).unwrap_or_else(|| "Untitled".into());
        let mut args = vec!["--choose-save".into(), name, "--".into()];
        args.extend(now.and_then(|path| path.parent().map(Path::to_owned)).or_else(|| folder(&mut options, "current_folder")).map(Into::into));
        Self::answer(Self::choose(server, handle, args).await)
    }

    async fn save_files(&self, #[zbus(object_server)] server: &ObjectServer, handle: OwnedObjectPath, _app: String, _window: String, _title: String, mut options: Options) -> Answer {
        let names = take::<Vec<Vec<u8>>>(&mut options, "files").unwrap_or_default();
        let mut args = vec!["--choose-folder".into(), "--".into()];
        args.extend(folder(&mut options, "current_folder").map(Into::into));
        let chosen = Self::choose(server, handle, args).await;
        Self::answer(chosen.map(|dirs| dirs.first().map_or_else(Vec::new, |dir| {
            names.iter().filter_map(|name| Some(free(dir, Path::new(OsStr::from_bytes(name.split(|byte| *byte == 0).next()?)).file_name()?))).collect()
        })))
    }
}

/// A name that no file has yet in that folder.
fn free(dir: &Path, name: &OsStr) -> PathBuf {
    let name = Path::new(name);
    let (stem, end) = (name.file_stem().unwrap_or_default().to_string_lossy(), name.extension().map(|end| format!(".{}", end.to_string_lossy())).unwrap_or_default());
    std::iter::once(dir.join(name)).chain((2..).map(|n| dir.join(format!("{stem} ({n}){end}")))).find(|path| path.symlink_metadata().is_err()).unwrap_or_else(|| dir.join(name))
}

#[derive(Clone, Default)]
struct Wanted { types: u32, cursor: u32, app: String }

type Wishes = Arc<Mutex<HashMap<OwnedObjectPath, Wanted>>>;

struct Cast { ask: async_channel::Sender<Ask>, wishes: Wishes }

/// What a program was allowed to see, until it ends or the person stops it.
struct Shown { wishes: Wishes, path: OwnedObjectPath, ask: async_channel::Sender<Ask> }

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Shown {
    fn close(&self) {
        self.wishes.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.path);
        let _ = self.ask.try_send(Ask::Over(self.path.to_string()));
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 1 }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl Cast {
    async fn create_session(&self, #[zbus(object_server)] server: &ObjectServer, _handle: OwnedObjectPath, session: OwnedObjectPath, app: String, _options: Options) -> Answer {
        self.wishes.lock().unwrap_or_else(PoisonError::into_inner).insert(session.clone(), Wanted { types: 3, cursor: 2, app });
        let _ = server.at(&session, Shown { wishes: self.wishes.clone(), path: session.clone(), ask: self.ask.clone() }).await;
        (0, HashMap::from([("session_id".into(), owned(session.to_string()))]))
    }

    fn select_sources(&self, _handle: OwnedObjectPath, session: OwnedObjectPath, _app: &str, mut options: Options) -> Answer {
        let mut wishes = self.wishes.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(wanted) = wishes.get_mut(&session) else { return no(2) };
        wanted.types = take(&mut options, "types").filter(|types| types & 3 != 0).unwrap_or(1);
        wanted.cursor = take(&mut options, "cursor_mode").unwrap_or(1);
        no(0)
    }

    async fn start(&self, _handle: OwnedObjectPath, path: OwnedObjectPath, _app: &str, _window: &str, _options: Options) -> Answer {
        let Some(wanted) = self.wishes.lock().unwrap_or_else(PoisonError::into_inner).get(&path).cloned() else { return no(2) };
        let (tell, told) = async_channel::bounded(1);
        if self.ask.try_send(Ask::Screen { app: wanted.app.clone(), screens: wanted.types & 1 != 0, windows: wanted.types & 2 != 0, answer: tell }).is_err() { return no(2) }
        let Ok(source) = told.recv().await else { return no(1) };
        let ask = self.ask.clone();
        match apart(move || cast(&source, &wanted, path, ask).map_err(|error| error.to_string())).await {
            Some(Ok(results)) => (0, results),
            Some(Err(error)) => { eprintln!("The screen cannot be shared: {error}"); no(2) }
            None => no(2),
        }
    }

    /// Whole screens and single windows.
    #[zbus(property)]
    fn available_source_types(&self) -> u32 { 3 }

    /// Hidden, in the picture, or told apart.
    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 { 7 }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 5 }
}

/// Starts the picture of `source` and gives where PipeWire has it.
fn cast(source: &Source, wanted: &Wanted, path: OwnedObjectPath, ask: async_channel::Sender<Ask>) -> zbus::Result<Options> {
    // A connection of its own: niri ends the picture when it closes.
    let bus = Connection::session()?;
    let service = Proxy::new(&bus, CAST, "/org/gnome/Mutter/ScreenCast", CAST)?;
    let none = HashMap::<&str, Value>::new();
    let session: OwnedObjectPath = service.call("CreateSession", &(none,))?;
    let session = Proxy::new(&bus, CAST, session, "org.gnome.Mutter.ScreenCast.Session")?;
    let cursor = match wanted.cursor { 2 => 1u32, 4 => 2, _ => 0 };
    let stream: OwnedObjectPath = match source {
        Source::Screen(name) => session.call("RecordMonitor", &(name, HashMap::from([("cursor-mode", Value::from(cursor))])))?,
        Source::Window(id) => session.call("RecordWindow", &(HashMap::from([("window-id", Value::from(*id)), ("cursor-mode", Value::from(cursor))]),))?,
    };
    let stream = Proxy::new(&bus, CAST, stream, "org.gnome.Mutter.ScreenCast.Stream")?;
    let mut added = stream.receive_signal("PipeWireStreamAdded")?;
    let ended = session.receive_signal("Closed")?;
    session.call::<_, _, ()>("Start", &())?;
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || if let Some(signal) = added.next() { let _ = tell.send(signal.body().deserialize::<u32>()); });
    let node = told.recv_timeout(std::time::Duration::from_secs(10)).map_err(|_| zbus::Error::Failure("niri gave no picture".into()))??;
    let mut about: HashMap<String, OwnedValue> = stream.get_property::<HashMap<String, OwnedValue>>("Parameters").unwrap_or_default();
    about.retain(|name, _| name == "size" || name == "position");
    about.insert("source_type".into(), OwnedValue::from(if matches!(source, Source::Screen(_)) { 1u32 } else { 2 }));
    let stop = { let session = session.clone(); Box::new(move || { let _ = session.call::<_, _, ()>("Stop", &()); }) };
    let _ = ask.try_send(Ask::Sharing { path: path.to_string(), app: wanted.app.clone(), stop });
    std::thread::spawn(move || {
        // The window that was shown closed, or the person stopped it.
        let mut ended = ended;
        let _ = ended.next();
        let _ = ask.try_send(Ask::Over(path.to_string()));
        drop(bus);
    });
    Ok(HashMap::from([("streams".into(), owned(vec![(node, about)]))]))
}

/// Serves the portal. Give it the setting again with [`Portal::set_dark`].
pub struct Portal { connection: Connection }

impl Portal {
    pub fn serve(dark: Arc<AtomicBool>, ask: async_channel::Sender<Ask>) -> zbus::Result<Self> {
        let connection = Builder::session()?
            .serve_at(PATH, Settings(dark))?
            .serve_at(PATH, Files)?
            .serve_at(PATH, Cast { ask, wishes: Wishes::default() })?
            .name(NAME)?.build()?;
        Ok(Self { connection })
    }

    pub fn set_dark(&self, dark: bool) {
        let told = self.connection.emit_signal(None::<&str>, PATH, "org.freedesktop.impl.portal.Settings", "SettingChanged", &(LOOK, "color-scheme", Value::from(look(dark))));
        if let Err(error) = told { eprintln!("Applications do not know the light or dark setting: {error}"); }
    }

    /// The person stopped it: the program hears that it is over.
    pub fn over(&self, path: &str) {
        let _ = self.connection.emit_signal(None::<&str>, path, "org.freedesktop.impl.portal.Session", "Closed", &());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_an_address_and_a_taken_name_another() {
        assert_eq!(address(Path::new("/home/a/Città 100%.png")), "file:///home/a/Citt%C3%A0%20100%25.png");
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free(dir.path(), OsStr::new("a.tar")), dir.path().join("a.tar"));
        std::fs::write(dir.path().join("a.tar"), "").unwrap();
        assert_eq!(free(dir.path(), OsStr::new("a.tar")), dir.path().join("a (2).tar"));
        let mut options = HashMap::from([("current_folder".to_owned(), owned(b"/home/a\0".to_vec())), ("no".to_owned(), owned(b"a\0".to_vec()))]);
        assert_eq!(folder(&mut options, "current_folder"), Some("/home/a".into()));
        assert_eq!(folder(&mut options, "no"), None);
    }
}
