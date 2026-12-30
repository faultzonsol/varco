//! A notification of the desktop, over D-Bus. Without a desktop that shows them, nothing happens.

/// `app` is the program's desktop file without its ending, which gives the icon.
#[cfg(target_os = "linux")]
pub fn show(app: &'static str, name: &'static str, title: &str, body: &str) {
    use std::collections::HashMap;
    let (title, body) = (title.to_owned(), plain(body));
    std::thread::spawn(move || {
        let Ok(bus) = zbus::blocking::Connection::session() else { return };
        let hints = HashMap::from([("desktop-entry", zbus::zvariant::Value::from(app))]);
        let actions: Vec<&str> = Vec::new();
        let place = "org.freedesktop.Notifications";
        let _ = bus.call_method(Some(place), "/org/freedesktop/Notifications", Some(place), "Notify", &(name, 0u32, app, title, body, actions, hints, -1i32));
    });
}

#[cfg(not(target_os = "linux"))]
pub fn show(_: &'static str, _: &'static str, _: &str, _: &str) {}

/// The body may hold markup: what others wrote is only text.
#[cfg(target_os = "linux")]
fn plain(text: &str) -> String {
    text.chars().take(300).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn text_from_others_is_never_markup() {
        assert_eq!(super::plain("<b>a</b> & b"), "&lt;b&gt;a&lt;/b&gt; &amp; b");
    }
}
