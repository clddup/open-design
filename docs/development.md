# 构建与测试

[返回首页](../README.md) · [使用指南](guide.md)

## 从源码运行

在仓库根目录执行以下命令。项目使用 Rust 1.97.1。macOS 需要 Xcode 命令行工具。Windows x64 请安装 MSVC 14.44（Visual Studio 2022 17.14）或更新的 C++ 工具集及 Windows SDK。首次构建会下载依赖和 Skia 预编译库。如果链接 Skia 时提示缺少 `__std_search_1` 或 `__std_find_first_of_trivial_pos_1`，请更新 MSVC 工具集；仅更新 VC++ 运行库不能补齐链接符号。

使用 mise 管理工具链时，先执行 `mise install`。未启用 shell 集成时，使用 `mise exec -- cargo build --workspace --locked`。

```sh
cargo build --workspace --locked
```

| 平台 | 启动命令 |
| --- | --- |
| macOS | `./target/debug/od-desktop` |
| Windows（PowerShell） | `.\target\debug\od-desktop.exe` |

桌面应用会从同一目录启动设计进程 `od-agent` 和只读连接进程 `od-mcp`，因此需要一起构建三个可执行文件。

## 模型与工作区

工作区默认在 macOS 的 `~/Library/Application Support/OpenDesign` 或 Windows 的 `%LOCALAPPDATA%\OpenDesign`。可用 `OD_WORKSPACE` 指定独立目录。在备份时退出应用并备份整个目录。

需要临时指定模型时，可通过环境变量设置：

| 变量 | 说明 |
| --- | --- |
| `OD_PROVIDER` | `openai`、`responses` 或 `anthropic` |
| `OD_API_URL` | 服务基址或完整接口地址 |
| `OD_MODEL` | 模型 ID，多个 ID 以逗号分隔 |
| `OD_API_KEY` | 模型服务密钥，请勿提交到仓库 |

网关按上游 API 格式设置推理请求头：Anthropic Messages 使用 Claude Code 格式，OpenAI Chat Completions 和 Responses 使用 Codex 格式。获取模型列表时不发送客户端标识。无需另行设置，不改变鉴权、模型参数和输出预算。见[推理请求头](adr/0012-inference-headers.md)。

## 验证和本机测试包

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --release --locked -p desktop-ui --example stage_probe
```

最后一项会打开万节点测试窗口，请在有 GPU 的桌面保持窗口可见。默认预热 30 帧，采集 300 个间隔，限时 60 秒。命令末尾加 `-- --long --live-edits` 可采集 3,000 个间隔（限时 240 秒），后台每次等待 200 ms 后修改一个对象；加 `--vector` 可关闭移动纹理缓存做对照。这只测画布路径，不含磁盘或模型延迟。Skia 缓存峰值不代表全部显存。

应用帧间隔 P95 目标为 16.7 ms，提交耗时不是显示耗时。macOS 另按 Metal 实际显示时间计算 P95，遮挡、未显示、回调缺失或超预算时不通过；Windows 目前只测应用侧。通过 `OD_LAYOUT_CAPTURES` 指定已有目录可保存布局测试截图。离屏测试把同一场景绘制到预留画布，仅验证软件投影和交互，不替代 GPU 合成测试。

macOS 工作台、演示和探针共用[画布提交节奏与实测记录](metal-pacing.md)。窗口被完全遮挡后暂停提交，恢复时只绘制最新状态；测量期间出现遮挡的结果仍然无效。

长会话回归：`cargo test --locked -p application --test history -- --nocapture` 检查 1,000 条消息下的快照复用、跨连接追加和会话切换；`cargo test --locked -p desktop-ui --lib long_history -- --nocapture` 检查变高消息的按需排版、底部跟随、上翻定位和旧版本点击。切入会话时仍读取完整历史，随后仅增量读取新消息。测试输出为本机平均耗时，不代表 GPU 显示帧率或模型响应速度。

- macOS：执行 `packaging/macos.sh`，在 `target/packaging` 下生成本机架构的临时签名 DMG，仅供本机测试，未公证。退出旧版本后替换应用即可升级；移除应用不会删除本地工作区。用 `python3 tests/desktop/finder.py target/packaging/OpenDesign-$(uname -m).dmg` 在临时副本和独立工作区测试冷启动、运行中打开和损坏文件隔离。
- Windows x64：安装 Python 3 和 Inno Setup 6 后，在 PowerShell 执行 `./packaging/windows.ps1`。目标是当前用户安装，卸载保留工作区。尚需 Windows 实机验证。
- 两平台脚本都从本机构建产物收集第三方声明。CI 不替代真实的窗口合成、输入法、跨屏、性能与产品验收。

当前阶段：已用独立进程和本机模拟模型测试生成、停止、按版本复核与只读交付。工作台框架待双平台验证。真实模型的四类作品质量尚未验收。见 [ADR-0001](adr/0001-native-design-host.md)。

## MCP 页面交付对照

测试通过独立的 `od-mcp` 读取 Folio 测试作品，按同一 revision 收集结构、样式、组件及预览。根据这些数据实现的[静态页面](../tests/handoff/index.html)不参与桌面构建。以下可选对照需要本机 Chrome、Python 3、Playwright 和 Pillow：

```sh
out=$(mktemp -d)
OD_HANDOFF_CAPTURE="$out/folio.json" cargo test --locked -p od-mcp --test handoff web_design
python3 tests/handoff/verify.py "$out/folio.json" "$out/browser.png"
```

在 1120 × 800、1× 下检查 26 个布局锚点（误差 ≤ 1 px）、全部文本、表格和组件复用。另记录 RGB 平均绝对误差及任一通道误差超过 16 的像素占比，字体与栅格化会影响结果。该样例验证读取与静态还原，不验证在线模型创作或自动生成业务逻辑。

## 真实模型验收（可选，可能计费）

默认测试不会调用线上模型。设置上文的模型环境变量后，每次只运行指定用例（`web`、`mobile`、`logo` 或 `poster`）。使用列表第一个模型，向该服务发送测试需求、设计结构和预览。海报还需要 `OD_POSTER_IMAGE` 指定一张允许外发的图片。

```sh
OD_LIVE_DESIGN=1 cargo test --locked -p od-agent --test live_design -- --ignored --exact web --nocapture
```

每个用例在 `target/acceptance` 的新目录中保存测试工作区、初版与修改版 PNG、SVG 和可编辑作品。检查单一画板、分类对象、文字溢出、覆盖最终画板和对应领域的同版本复核记录、选区修改、撤销重做、重启和重新导入。Logo 另存 `first.sizes.png` 和 `final.sizes.png`。目录含会话内容，不要提交或直接分享。通过只证明这些检查成立；还要对照[四类作品质量标准](product-and-architecture.md)人工评审两版成品，不能把存在复核记录当成视觉合格。

Web 用例在两版中都要求同一组件至少有两处互不重叠的排版位置。独立复核可以对照截图和匿名的组件位置，检查列表行距、卡片对齐与重复控件的尺寸。是否复用了正确的工单内容、页面是否完整仍需人工评审。见 [ADR-0030](adr/0030-web-review.md)。

Logo 整板复核会告知模型：排除路径图层后，32、64、128 像素的对照图各有多少像素变化。验收用例另存移走路径几何后的 `*.control.png` 和 `*.control.svg`。使用上述 MCP 对照相同的本地 Chrome、Python 3、Playwright 和 Pillow，在验收目录的 `first.svg` 和 `final.svg` 上分别执行 `python3 tests/logo/verify.py <SVG路径>`，检查浏览器中路径图形是否可见、位置是否与 PNG 对应。只运行 Rust 测试不包含此检查。见 [ADR-0031](adr/0031-logo-path-evidence.md)。不调用模型也可验证固定样例：

```sh
OD_LAYOUT_CAPTURES="$PWD/target/ui-live" cargo test --locked -p od-agent --test live_design logo_requires
python3 tests/logo/verify.py target/ui-live/logo.svg
```

手机用例指定 390×844 逻辑点，在初版与改字后分别检查标题和「开始导航」按钮容器的画板内位置（顶部至少 48、底部至少 34），按钮裁剪后的包围框至少 44×44。这是该用例的设计要求，不代表真实设备安全区或交互热区已验证。见 [ADR-0024](adr/0024-mobile-review.md)。

海报用例检查初版和修改版实际 PNG 为 1800×2400，且与当前画布及重开后的渲染一致。另在隔离副本中隐藏指定照片，若输出不变则验收失败。控制台记录可测的素材尺寸、裁剪尺寸和放大倍率，仍需人工判断清晰度和图文融合效果。
