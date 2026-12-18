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
    d.context.input.command = true;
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
    d.context.input.command = false;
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

#[test]
fn plain_wheel_scrolls_vertically_shift_scrolls_horizontally() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    d.app.state.activity.current_run = Some("running".into());
    let start = d.app.canvas.view;
    d.context.input.pointer = Some(d.point(100., 52.));
    d.context.input.scroll = 48.;
    d.context.input.scroll_notches = true;
    d.frame();
    let first = d.app.canvas.view;
    assert_eq!(first.zoom, start.zoom);
    assert_eq!(first.x, start.x);
    assert!(first.y < start.y && first.y > start.y - 48.);
    std::thread::sleep(Duration::from_millis(115));
    d.frame();
    assert!((d.app.canvas.view.y - (start.y - 48.)).abs() < 0.001);
    d.context.input.shift = true;
    d.context.input.scroll_x = -48.; // CPUI translates Shift + wheel before dispatch.
    d.context.input.scroll_notches = true;
    d.frame();
    std::thread::sleep(Duration::from_millis(115));
    d.frame();
    let end = d.app.canvas.view;
    assert_eq!(start.zoom, end.zoom);
    assert!((end.x - start.x - 48.).abs() < 0.001);
    assert!((end.y - start.y + 48.).abs() < 0.001);
    Ok(())
}

#[test]
fn space_drag_on_an_object_is_temporary_and_does_not_edit() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    d.app.state.activity.current_run = Some("running".into());
    let (bridge, requests) = Bridge::recording();
    d.app.bridge = bridge;
    d.app.canvas.selected = vec!["secondary".into()];
    let start = d.app.canvas.view;
    let from = d.point(100., 52.);
    d.context.input.push_key(Key::Space);
    d.drag(from, (from.0 + 83., from.1 - 22.));
    let end = d.app.canvas.view;
    assert_eq!(end.zoom, start.zoom);
    assert_eq!((end.x, end.y), (start.x + 83., start.y - 22.));
    assert_eq!(d.app.canvas.selected, ["secondary"]);
    assert!(!d.app.canvas.hand && !d.app.canvas.dragging());
    let next = d.point(100., 52.);
    d.drag(next, next);
    assert_eq!(d.app.canvas.selected, ["primary"]);
    assert!(
        requests
            .try_iter()
            .all(|(_, cmd, _)| matches!(cmd, Command::View(..)))
    );
    Ok(())
}

#[test]
fn dragging_blank_space_preserves_the_target_but_clicking_clears_it() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    let area = d.app.stage.frame.as_ref().unwrap().area;
    let from = (area.x + 5., area.y + 5.);
    d.app.canvas.selected = vec!["primary".into()];
    d.drag(from, (from.0 + 28., from.1 + 14.));
    assert_eq!(d.app.canvas.selected, ["primary"]);
    d.drag(from, from);
    assert!(d.app.canvas.selected.is_empty());
    Ok(())
}

#[test]
fn pinch_is_immediate_and_scrolling_the_chat_does_not_move_the_canvas() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    let start = d.app.canvas.view;
    let center = d.point(100., 52.);
    d.context.input.pinch = Some(cpui::Pinch {
        center,
        factor: 1.5,
    });
    d.frame();
    let zoomed = d.app.canvas.view;
    assert!((zoomed.zoom - start.zoom * 1.5).abs() < 0.001);
    let point = d.point(100., 52.);
    assert!((point.0 - center.0).abs() < 0.01 && (point.1 - center.1).abs() < 0.01);
    d.context.input.pointer = Some(d.find("设计需求"));
    d.context.input.scroll_notches = true;
    d.context.input.scroll = 48.;
    d.frame();
    assert_eq!(zoomed, d.app.canvas.view);
    Ok(())
}

#[test]
fn hand_drag_across_pane_boundary_releases_without_losing_region() -> Result<()> {
    let mut d = Desk::new(1420., 900.)?;
    d.click("抓手");
    let region = [(40., 50.), (140., 80.)];
    d.app.canvas.region = Some(region);
    let start = d.app.canvas.view;
    let p = d.point(100., 52.);
    let end = d.find("设计需求");
    d.drag(p, end);
    assert!(!d.app.canvas.dragging());
    let moved = d.app.canvas.view;
    assert!((moved.x - start.x - (end.0 - p.0)).abs() < 0.01);
    assert_eq!(d.app.canvas.region, Some(region));
    d.context.input.pointer = Some(p);
    d.frame();
    assert_eq!(d.app.canvas.view, moved);
    Ok(())
}
