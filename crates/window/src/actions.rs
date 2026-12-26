//! What the keys do. The same keys as the browsers people come from; Cmd in place of Ctrl on a
//! Mac.

use gpui_kit::{App, KeyBinding};

gpui_kit::actions!(browser, [
    NewTab, NewWindow, NewPrivateWindow, CloseTab, CloseWindow, ReopenTab, NextTab, PrevTab, MoveTabLeft, MoveTabRight,
    Tab1, Tab2, Tab3, Tab4, Tab5, Tab6, Tab7, Tab8, LastTab, FocusAddress, Back, Forward, Reload, Find, FindNext, FindPrev,
    ZoomIn, ZoomOut, ZoomReset, Bookmark, ToggleBookmarksBar, ShowHistory, ShowBookmarks, ShowDownloads, ShowSettings,
    ShowMenu, Fullscreen, Dismiss, Quit,
]);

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
        "secondary-shift-b" => ToggleBookmarksBar,
        "secondary-j" => ShowDownloads,
        "secondary-shift-o" => ShowBookmarks,
        "secondary-," => ShowSettings,
        "f10" => ShowMenu,
        "f11" => Fullscreen,
        "escape" => Dismiss,
        "secondary-q" => Quit,
    );
    if cfg!(target_os = "macos") {
        keys!("cmd-[" => Back, "cmd-]" => Forward, "cmd-y" => ShowHistory, "ctrl-cmd-f" => Fullscreen);
    } else {
        keys!("alt-left" => Back, "alt-right" => Forward, "ctrl-h" => ShowHistory, "alt-d" => FocusAddress, "alt-f" => ShowMenu);
    }
}
