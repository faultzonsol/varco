//! What the keys do. The same keys as the browsers people come from; Cmd in place of Ctrl on a
//! Mac.

use gpui_kit::{App, KeyBinding, NoAction};

gpui_kit::actions!(browser, [
    NewTab, NewWindow, NewPrivateWindow, CloseTab, CloseWindow, ReopenTab, NextTab, PrevTab, MoveTabLeft, MoveTabRight,
    Tab1, Tab2, Tab3, Tab4, Tab5, Tab6, Tab7, Tab8, LastTab, FocusAddress, Back, Forward, Reload, Find, FindNext, FindPrev,
    ZoomIn, ZoomOut, ZoomReset, Bookmark, ToggleBookmarksBar, ShowHistory, ShowBookmarks, ShowDownloads, ShowSettings,
    ShowMenu, Fullscreen, Dismiss, Quit, BookmarkAll, SavePage, PasteAndGo, SearchTabs, ClearData, ShowShortcuts, MuteTab,
    DuplicateTab, NextControl, PrevControl, ReadingView,
]);

/// The keys as the window lists them.
pub const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Tabs and windows", &[
        ("New tab", "Ctrl+T"),
        ("Close tab", "Ctrl+W"),
        ("Reopen closed tab", "Ctrl+Shift+T"),
        ("Search tabs", "Ctrl+Shift+A"),
        ("Next or previous tab", "Ctrl+Tab, Ctrl+Shift+Tab"),
        ("Go to tab 1 to 8, or the last", "Ctrl+1 … Ctrl+9"),
        ("Move the tab", "Ctrl+Shift+PageUp, PageDown"),
        ("Duplicate tab", "Ctrl+Shift+K"),
        ("Mute tab", "Ctrl+M"),
        ("New window", "Ctrl+N"),
        ("New private window", "Ctrl+Shift+N"),
    ]),
    ("Address bar", &[
        ("Go to the address bar", "Ctrl+L"),
        ("Open in a new tab", "Ctrl+Enter"),
        ("Go to the copied address", "Ctrl+Shift+V"),
        ("Search only one place", "@"),
        ("Remove a suggestion", "Shift+Delete"),
    ]),
    ("Page", &[
        ("Back and forward", if cfg!(target_os = "macos") { "Ctrl+[, Ctrl+]" } else { "Alt+←, Alt+→" }),
        ("Reload", "Ctrl+R"),
        ("Reading view", "F9"),
        ("Find in page", "Ctrl+F"),
        ("Next or previous match", "F3, Shift+F3"),
        ("Zoom in, out, usual size", "Ctrl++, Ctrl+-, Ctrl+0"),
        ("Save page", "Ctrl+S"),
        ("Full screen", "F11"),
    ]),
    ("Library", &[
        ("Bookmark this page", "Ctrl+D"),
        ("Bookmark all tabs", "Ctrl+Shift+D"),
        ("Show bookmarks bar", "Ctrl+Shift+B"),
        ("Bookmarks", "Ctrl+Shift+O"),
        ("History", if cfg!(target_os = "macos") { "Ctrl+Y" } else { "Ctrl+H" }),
        ("Downloads", "Ctrl+J"),
        ("Clear browsing data", "Ctrl+Shift+Delete"),
    ]),
    ("Varco", &[
        ("Menu", "F10"),
        ("Settings", "Ctrl+,"),
        ("Keyboard shortcuts", "Ctrl+/"),
        ("Next or previous control", "Tab, Shift+Tab"),
        ("Quit", "Ctrl+Q"),
    ]),
];

pub fn bind(cx: &mut App) {
    macro_rules! keys {
        ($($key:literal => $action:expr),* $(,)?) => { cx.bind_keys([$(KeyBinding::new($key, $action, None)),*]) };
    }
    keys!(
        "secondary-t" => NewTab,
        "secondary-n" => NewWindow,
        "secondary-shift-n" => NewPrivateWindow,
        "secondary-shift-p" => NewPrivateWindow,
        "secondary-w" => CloseTab,
        "secondary-f4" => CloseTab,
        "secondary-shift-w" => CloseWindow,
        "secondary-shift-t" => ReopenTab,
        "ctrl-tab" => NextTab,
        "ctrl-shift-tab" => PrevTab,
        "ctrl-pagedown" => NextTab,
        "ctrl-pageup" => PrevTab,
        "ctrl-shift-pageup" => MoveTabLeft,
        "ctrl-shift-pagedown" => MoveTabRight,
        "secondary-1" => Tab1,
        "secondary-2" => Tab2,
        "secondary-3" => Tab3,
        "secondary-4" => Tab4,
        "secondary-5" => Tab5,
        "secondary-6" => Tab6,
        "secondary-7" => Tab7,
        "secondary-8" => Tab8,
        "secondary-9" => LastTab,
        "secondary-l" => FocusAddress,
        "secondary-k" => FocusAddress,
        "f6" => FocusAddress,
        "secondary-r" => Reload,
        "f5" => Reload,
        "secondary-f" => Find,
        "secondary-g" => FindNext,
        "f3" => FindNext,
        "secondary-shift-g" => FindPrev,
        "shift-f3" => FindPrev,
        "secondary-=" => ZoomIn,
        "secondary-+" => ZoomIn,
        "secondary--" => ZoomOut,
        "secondary-0" => ZoomReset,
        "secondary-d" => Bookmark,
        "secondary-shift-d" => BookmarkAll,
        "secondary-s" => SavePage,
        "f9" => ReadingView,
        "secondary-shift-a" => SearchTabs,
        "secondary-shift-delete" => ClearData,
        "secondary-/" => ShowShortcuts,
        "secondary-shift-k" => DuplicateTab,
        "secondary-shift-b" => ToggleBookmarksBar,
        "secondary-j" => ShowDownloads,
        "secondary-shift-o" => ShowBookmarks,
        "secondary-," => ShowSettings,
        "f10" => ShowMenu,
        "f11" => Fullscreen,
        "escape" => Dismiss,
        "secondary-q" => Quit,
    );
    cx.bind_keys([
        KeyBinding::new("tab", NextControl, Some("Shell")),
        KeyBinding::new("shift-tab", PrevControl, Some("Shell")),
        KeyBinding::new("tab", NextControl, Some("Shell > Input")),
        KeyBinding::new("shift-tab", PrevControl, Some("Shell > Input")),
        // In a page they are the page's: a text pasted as it is, a word deleted.
        KeyBinding::new("secondary-shift-v", PasteAndGo, Some("Shell")),
        KeyBinding::new("secondary-shift-v", NoAction, Some("Page")),
        KeyBinding::new("ctrl-m", MuteTab, Some("Shell")),
    ]);
    if cfg!(target_os = "macos") {
        keys!("cmd-[" => Back, "cmd-]" => Forward, "cmd-y" => ShowHistory, "ctrl-cmd-f" => Fullscreen);
    } else {
        keys!("alt-left" => Back, "alt-right" => Forward, "ctrl-h" => ShowHistory, "alt-d" => FocusAddress, "alt-f" => ShowMenu);
    }
}
