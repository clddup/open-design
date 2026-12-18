use super::*;

#[test]
fn running_task_keeps_navigation_live_and_separate_from_edits() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    d.app.state.activity.current_run = Some("running".into());
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    let p = d.point(100., 52.);
    let area = d.app.stage.frame.as_ref().unwrap().area;
    let start = d.app.canvas.view;
    d.context.input.pointer = Some(p);
    d.context.input.scroll = -48.;
    d.context.input.scroll_notches = true;
    d.frame();
    let first = d.app.canvas.view.zoom;
    assert!(first > start.zoom);
    std::thread::sleep(Duration::from_millis(120));
    d.frame();
    let zoomed = d.app.canvas.view;
    assert!(zoomed.zoom > first);
    let anchored = zoomed.world((p.0 - area.x, p.1 - area.y));
    assert!((anchored.0 - 100.).abs() < 0.01 && (anchored.1 - 52.).abs() < 0.01);
    d.context.input.scroll = 12.5;
    d.context.input.scroll_x = -7.25;
    d.frame();
    let moved = d.app.canvas.view;
    assert_eq!(moved.zoom, zoomed.zoom);
    assert_eq!((moved.x, moved.y), (zoomed.x + 7.25, zoomed.y - 12.5));
    d.context.input.middle_pressed = true;
    d.context.input.middle_down = true;
    d.frame();
    d.context.input.pointer = Some((p.0 + 30., p.1 + 25.));
    d.context.input.middle_down = false;
    d.context.input.middle_released = true;
    d.frame();
    assert_eq!(d.app.canvas.view.x, moved.x + 30.);
    assert_eq!(d.app.canvas.view.y, moved.y + 25.);
    let from = (area.x + 5., area.y + 5.);
    d.drag(from, (from.0 + 20., from.1 + 40.));
    assert_eq!(d.app.canvas.view.x, moved.x + 50.);
    assert_eq!(d.app.canvas.view.y, moved.y + 65.);
    assert!(
        requests
            .try_iter()
            .all(|(_, cmd, _)| matches!(cmd, Command::View(..)))
    );
    Ok(())
}

#[test]
fn scrolling_then_closing_persists_the_last_view_without_an_edit() -> Result<()> {
    let mut d = Desk::new(1240., 760.)?;
    d.context.input.pointer = Some(d.point(12., 14.));
    for _ in 0..6 {
        d.context.input.scroll = 4.25;
        d.frame();
    }
    let view = d.app.canvas.view;
    d.app.auto_fit();
    d.frame();
    assert_eq!(d.app.canvas.view, view);
    let revision = d.app.state.revision;
    drop(d.app);
    let state = Host::open(d._root.path())?.snapshot()?;
    assert_eq!(state.current.view, Some([view.x, view.y, view.zoom]));
    assert_eq!(state.revision, revision);
    Ok(())
}

#[test]
fn open_shortcut_stays_inside_the_sidebar_and_archive_is_gone() -> Result<()> {
    let mut d = Desk::new(1240., 760.)?;
    d.context.input.pointer = Some(d.find("打开作品"));
    d.frame();
    d.context.input.time = Some(Instant::now() + Duration::from_secs(2));
    d.frame();
    save_capture(&d.screen, "open-tooltip", &d.app)?;
    d.click("会话选项");
    assert!(d.find("置顶").0 > 0.);
    assert!(
        d.context
            .accessibility()
            .nodes
            .iter()
            .all(|(_, n)| !n.label().unwrap_or_default().contains("归档"))
    );
    Ok(())
}
