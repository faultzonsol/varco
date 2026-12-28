use super::*;

fn tasks() -> Vec<Task> {
    [
        ("varco", "The Rust Programming Language - Varco"),
        ("varco-files", "Home — Files"),
        ("varco-terminal", "Terminal"),
        ("varco-settings", "Settings"),
    ].into_iter().enumerate().map(|(i, (app, title))| Task {
        id: 100 + i as u64, app: app.into(), title: title.into(), focused: i == 1, minimized: i == 2,
    }).collect()
}

fn bar(width: i32) -> Bar {
    let tasks = tasks();
    Bar {
        prefs: Preferences::default(), saved: false, hover: None, controls: layout(width, false, &tasks),
        clock: "14:35".into(), notice: String::new(), tasks,
    }
}

#[test]
fn hit_targets_fit_the_bar_and_confirmation_separates_destructive_actions() {
    for width in [120, 239, 240, 359, 360, 540, 759, 760, 860, 1080, 1280, 1920] {
        let idle = layout(width, false, &tasks());
        let confirm = layout(width, true, &tasks());
        assert_eq!(hit(&idle, (40., 20.)), Some(Action::Apps));
        assert_eq!(hit(&idle, (40., -1.)), None);
        let end = (width as f64 - 41., 20.);
        assert_eq!(hit(&idle, end), Some(Action::Exit));
        assert_eq!(hit(&confirm, end), Some(Action::Cancel));
        assert_eq!(hit(&idle, (width as f64 - 1., 51.)), Some(Action::ShowDesktop));
        for controls in [idle, confirm] {
            for pair in controls.windows(2) { assert!(pair[0].left + pair[0].width < pair[1].left); }
            for c in &controls {
                assert!(c.left >= 0 && c.width > 0 && c.left + c.width <= width);
                assert_eq!(hit(&controls, ((c.left + c.width / 2) as f64, 26.)), Some(c.action));
            }
        }
    }
}

#[test]
fn focused_task_stays_reachable_when_captions_collapse() {
    let mut list = tasks();
    list[1].focused = false;
    list[3].focused = true;
    let controls = layout(360, false, &list);
    assert!(controls.iter().any(|c| c.action == Action::Task(list[3].id)));
    let wide = layout(1280, false, &list);
    for task in list { assert!(wide.iter().any(|c| c.action == Action::Task(task.id))); }
}

#[test]
fn shortcuts_follow_the_panel_edge_and_wrap_on_short_displays() {
    for bottom in [true, false] {
        let top = if bottom { 0. } else { HEIGHT as f64 };
        for (i, (action, _)) in apps().enumerate() {
            let position = (57., top + 43. + i as f64 * 94.);
            assert_eq!(desktop_hit(1280, 800, position, bottom), Some(action));
            let wrapped = (57. + (i / 2) as f64 * 114., top + 43. + (i % 2) as f64 * 94.);
            assert_eq!(desktop_hit(640, 250, wrapped, bottom), Some(action));
        }
        assert_eq!(desktop_hit(1280, 800, (57., if bottom { 795. } else { 5. }), bottom), None);
        assert_eq!(desktop_hit(0, 0, (0., 0.), bottom), None);
        assert_eq!(desktop_hit(1280, 800, (600., 300.), bottom), None);
    }
}

#[test]
fn small_buffers_and_long_titles_are_clipped() {
    for width in [0, 38, 40, 120, 240, 360, 640, 768, 1280] {
        let mut bar = bar(width);
        let mut pixels = vec![0; width as usize * HEIGHT as usize * 4];
        bar.draw(&mut pixels, width);
        assert!(pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        bar.prefs.light = true;
        bar.notice = "File saved ".repeat(20);
        bar.draw(&mut pixels, width);
        bar.controls = layout(width, true, &bar.tasks);
        bar.draw(&mut pixels, width);
    }
}

#[test]
fn pins_match_shortcuts_and_hide_a_missing_guest_browser() {
    let controls = layout(1280, false, &[]);
    let guest_without_browser = std::env::var_os("VARCO_SESSION").is_some()
        && !std::path::Path::new("/usr/bin/varco").is_file();
    let first = if guest_without_browser { Action::Files } else { Action::Browser };
    assert_eq!(hit(&controls, (132., 26.)), Some(first));
    assert_eq!(desktop_hit(1280, 800, (57., 43.), true), Some(first));
    for (i, (action, _)) in apps().enumerate() {
        assert_eq!(hit(&controls, (132. + i as f64 * 48., 26.)), Some(action));
    }
}

#[test]
fn hover_highlights_only_the_hit_desktop_tile() {
    let mut normal = [64, 39, 26, 255].repeat(640 * 480);
    let mut hover = normal.clone();
    shortcuts(&mut normal, 640, 480, None, true);
    let action = desktop_hit(640, 480, (57., 43.), true);
    shortcuts(&mut hover, 640, 480, action, true);
    assert_ne!(normal, hover);
    assert_eq!(normal[640*94*4..], hover[640*94*4..]);
}
