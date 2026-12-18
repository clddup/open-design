//! Explicit, potentially billable acceptance runs. No mocks and no user workspace.
use anyhow::{Context, Result, ensure};
use application::{Command, Format, Host, Reference, Request, Selection, Snapshot};
use model_gateway::Gateway;
use serde_json::Value;
use std::{
    env, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[path = "live_design/logo_checks.rs"]
mod logo_checks;
#[path = "live_design/poster_checks.rs"]
mod poster_checks;
#[path = "live_design/web_checks.rs"]
mod web_checks;

struct Case {
    name: &'static str,
    brief: &'static str,
    title: &'static str,
    revision: &'static str,
    required: &'static [&'static str],
}

#[test]
#[ignore = "需要已授权的视觉模型，可能计费"]
fn web() -> Result<()> {
    run(Case {
        name: "web",
        brief: "为团队工单产品做完整的 Web 工作台，标题为「待分派」。让用户能一眼判断优先级并分派工单。用可复用组件表达重复工单。",
        title: "待分派",
        revision: "待处理",
        required: &["text", "component", "instance"],
    })
}

#[test]
#[ignore = "需要已授权的视觉模型，可能计费"]
fn mobile() -> Result<()> {
    run(Case {
        name: "mobile",
        brief: "做一个手机端徒步 App 的路线详情页，标题为「白沙岭」。突出路线难度、里程和主操作。使用 390×844 逻辑点画板，顶部预留 48、底部预留 34，标题和主操作都放在安全区内。「开始导航」文字直接放在独立的按钮 Frame 内，按钮至少 44×44。",
        title: "白沙岭",
        revision: "青松岭",
        required: &["text"],
    })
}

#[test]
#[ignore = "需要已授权的视觉模型，可能计费"]
fn logo() -> Result<()> {
    run(logo_case())
}

fn logo_case() -> Case {
    Case {
        name: "logo",
        brief: "为精品咖啡店 Morrow 设计一套单一的组合标志。独立可编辑的 Morrow 字标，搭配原创矢量路径图形，缩小时保持清晰。",
        title: "Morrow",
        revision: "MORROW",
        required: &["text", "path"],
    }
}

#[test]
#[ignore = "需要已授权的视觉模型与可外发的海报参考图，可能计费"]
fn poster() -> Result<()> {
    run(Case {
        name: "poster",
        brief: "用附件图片作为视觉主体，以「微光」为标题设计 1800×2400 的摄影展海报。9 月 12 日，旧港艺术馆。将图片与图形效果、排版融合。",
        title: "微光",
        revision: "暮光",
        required: &["text", "image"],
    })
}

fn run(case: Case) -> Result<()> {
    ensure!(
        env::var("OD_LIVE_DESIGN").as_deref() == Ok("1"),
        "外发未启用"
    );
    let gateway = Gateway::from_env()?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/acceptance")
        .join(format!("{}-{}", case.name, Uuid::new_v4()));
    fs::create_dir_all(&dir)?;
    println!("验收目录：{}", dir.display());
    let mut host = Host::open(&dir.join("work"))?;
    host.configure(gateway, env!("CARGO_BIN_EXE_od-agent").into());
    if case.name == "poster" {
        let path = env::var_os("OD_POSTER_IMAGE").context("请指定可发送的 OD_POSTER_IMAGE")?;
        let file = Path::new(&path);
        ensure!(
            file.is_file() && file.metadata()?.len() <= 16 * 1024 * 1024,
            "参考图无效"
        );
        let id = host.snapshot()?.current.id;
        host.handle(Command::Reference(
            id,
            Reference::Clipboard(fs::read(file)?),
        ))?;
    }
    let brief = format!("{} 标题或字标放在独立的文字对象中。", case.brief);
    let first = turn(&mut host, case.name, brief, vec![], &dir.join("first"))?;
    let id = check_objects(&dir.join("first.opendesign"), &case, case.title, &first)?;
    let edit = format!(
        "仅把选中的文字改为「{}」，保持其他对象不变。",
        case.revision
    );
    let last = turn(
        &mut host,
        case.name,
        edit,
        vec![id.clone()],
        &dir.join("final"),
    )?;
    let updated = check_objects(&dir.join("final.opendesign"), &case, case.revision, &last)?;
    ensure!(updated == id, "文字节点身份发生变化");
    ensure!(
        first.scene.png(1440)? != last.scene.png(1440)?,
        "编辑未产生可见变化"
    );
    verify_recovery(host, &dir, &first, &last)
}

fn verify_recovery(mut host: Host, dir: &Path, first: &Snapshot, last: &Snapshot) -> Result<()> {
    host.handle(Command::Undo)?;
    ensure!(
        host.snapshot()?.scene.png(1440)? == first.scene.png(1440)?,
        "撤销未恢复初版"
    );
    host.handle(Command::Redo)?;
    drop(host);
    let restored = Host::open(&dir.join("work"))?.snapshot()?;
    ensure!(
        restored.scene.png(1440)? == last.scene.png(1440)?,
        "重启后设计不一致"
    );
    let mut other = Host::open(&dir.join("import"))?;
    other.handle(Command::Import(dir.join("final.opendesign")))?;
    ensure!(
        other.snapshot()?.scene.png(1440)? == last.scene.png(1440)?,
        "导入后设计不一致"
    );
    Ok(())
}

fn turn(
    host: &mut Host,
    domain: &str,
    brief: String,
    ids: Vec<String>,
    out: &Path,
) -> Result<Snapshot> {
    let before = host.snapshot()?;
    host.handle(Command::Send(Request {
        conversation: before.current.id,
        model: before.activity.first_model().context("未配置模型")?,
        region: None,
        restrict: !ids.is_empty(),
        scope: Selection {
            design: before.current.design,
            base: before.revision,
            ids,
        },
        text: format!("{brief} 请对最终画板调用独立视觉复核（review 的 domain 设为 {domain}，ids 包含画板 ID），如有修正请再次复核最终版本。"),
    }))?;
    let mut last_event = Instant::now();
    while host.running() {
        if host.poll()? {
            last_event = Instant::now();
        }
        ensure!(
            last_event.elapsed() < Duration::from_secs(910),
            "测试任务长时间无事件"
        );
        thread::sleep(Duration::from_millis(25));
    }
    let after = host.snapshot()?;
    ensure!(after.revision > before.revision, "没有提交设计修改");
    for format in [Format::Design, Format::Png, Format::Svg] {
        host.handle(Command::Export(out.to_path_buf(), format))?;
    }
    ensure!(after.current.last_turn.is_none(), "本轮未正常结束");
    ensure!(after.scene.board_count() == 1, "不是单一作品");
    check_review(&after, domain, out)?;
    check_text(&after)?;
    Ok(after)
}

fn check_review(after: &Snapshot, domain: &str, out: &Path) -> Result<()> {
    let board = after.scene.board_id(0).context("缺少画板")?;
    let scope = after
        .messages
        .iter()
        .rev()
        .filter(|m| m.role == "review" && m.revision == Some(after.revision))
        .filter_map(|m| m.review_scope.as_ref())
        .find(|s| s.domain == domain && s.targets.iter().any(|id| id == board))
        .context("缺少覆盖最终画板及对应设计类型的独立复核")?;
    if domain == "logo" {
        let proof = after.scene.logo_proof(&scope.targets)?;
        fs::write(out.with_extension("sizes.png"), proof)?;
    }
    Ok(())
}

fn check_text(after: &Snapshot) -> Result<()> {
    let contrast = after.scene.text_contrast();
    println!(
        "v{} 纯色文字对比度：已检查 {} / {}，低对比度 {}，达到检查预算：{}。仍需人工评审。",
        after.revision,
        contrast.pairs.len(),
        contrast.total,
        contrast.low_ids.len(),
        contrast.limited
    );
    ensure!(after.scene.text_overflow().is_empty(), "存在文字溢出");
    let coverage = after.scene.text_coverage();
    ensure!(
        coverage.checked > 0 && !coverage.limited,
        "文字遮挡检查未覆盖或超出预算"
    );
    ensure!(
        coverage.covered_by.is_empty(),
        "存在文字被不透明图层完全遮挡"
    );
    Ok(())
}

fn check_objects(file: &Path, case: &Case, expected: &str, state: &Snapshot) -> Result<String> {
    let design: Value = serde_json::from_slice(&fs::read(file)?)?;
    let nodes = design["nodes"].as_object().context("缺少节点")?;
    for kind in case.required {
        ensure!(
            nodes.values().any(|n| n["content"]["kind"] == *kind),
            "缺少 {kind} 对象"
        );
    }
    let board = nodes
        .values()
        .find(|n| n["content"]["kind"] == "artboard")
        .context("缺少画板")?;
    let width = board["width"].as_f64().context("画板宽度")?;
    let height = board["height"].as_f64().context("画板高度")?;
    let id = nodes
        .iter()
        .find(|(_, n)| n["content"]["kind"] == "text" && n["content"]["text"] == expected)
        .map(|(id, _)| id.clone())
        .context("未找到独立可编辑标题")?;
    match case.name {
        "web" => web_checks::check(state)?,
        "mobile" => {
            ensure!(width == 390. && height == 844., "手机画板尺寸不符");
            check_mobile(state, nodes, &id)?;
        }
        "poster" => {
            ensure!(width == 1800. && height == 2400., "海报尺寸不符");
            poster_checks::check(file, design, state)?;
        }
        "logo" => logo_checks::check(file, design, state)?,
        _ => {}
    }
    Ok(id)
}

fn check_mobile(
    state: &Snapshot,
    nodes: &serde_json::Map<String, Value>,
    title: &str,
) -> Result<()> {
    let (label, action) = nodes
        .iter()
        .find(|(_, n)| n["content"]["kind"] == "text" && n["content"]["text"] == "开始导航")
        .context("缺少开始导航文字")?;
    let button = action["parent"].as_str().context("缺少主按钮容器")?;
    let frame = nodes.get(button).context("主按钮容器不存在")?;
    ensure!(frame["content"]["kind"] == "frame", "主按钮不是独立 Frame");
    let bounds = |id: &str| {
        state
            .scene
            .focus(&[id.into()])
            .context("对象未进入渲染范围")
    };
    let board = state.scene.board_id(0).context("缺少手机画板")?;
    bounds(label)?;
    check_mobile_bounds(bounds(board)?, bounds(title)?, bounds(button)?)
}

fn check_mobile_bounds([_, y, w, h]: [f32; 4], title: [f32; 4], button: [f32; 4]) -> Result<()> {
    ensure!(w == 390. && h == 844., "渲染后的手机画板尺寸不符");
    for (name, [_, top, _, height]) in [("标题", title), ("主按钮", button)] {
        let bottom = h - (top - y) - height;
        ensure!(top - y >= 48. && bottom >= 34., "{name}超出测试安全区");
    }
    ensure!(
        button[2] >= 44. && button[3] >= 44.,
        "主按钮裁剪后不足 44×44"
    );
    Ok(())
}

#[test]
fn mobile_fixture_checks_visual_boxes_relative_to_the_screen() {
    let board = [-20., 300., 390., 844.];
    let title = [0., 348., 180., 36.];
    let button = [0., 1066., 350., 44.];
    assert!(check_mobile_bounds(board, title, button).is_ok());
    for (index, value) in [(1, 1067.), (2, 43.), (3, 43.)] {
        let mut small_or_clipped = button;
        small_or_clipped[index] = value;
        assert!(check_mobile_bounds(board, title, small_or_clipped).is_err());
    }
    assert!(check_mobile_bounds(board, [0., 347., 180., 36.], button).is_err());
}
