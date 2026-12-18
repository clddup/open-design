# OpenDesign

原生设计 Agent 的开发版。**直接在仓库根目录构建**，不需要 Node.js 或 WebView。
[产品与技术方案](docs/product-and-architecture.md)描述目标，不是已完成能力清单。

## 启动

需要 Rust 2024 工具链及系统的 C++ 构建环境（macOS 上使用 Xcode 工具，Windows 上使用 MSVC 与 Windows SDK）。开发使用 Rust 1.97.1，项目根目录运行 `mise install`；未启用 shell 集成时使用 `mise exec -- cargo …`。首次构建会下载依赖与 Skia 预编译库。

```sh
cargo build --workspace --locked
./target/debug/od-desktop
```

Windows 运行 `target\debug\od-desktop.exe`。不要只构建桌面包：同级的 `od-agent` 和 `od-mcp` 分别负责设计任务和外部只读连接。

- 工作区默认在 macOS 的 `~/Library/Application Support/OpenDesign` 或 Windows 的 `%LOCALAPPDATA%\OpenDesign`。可用 `OD_WORKSPACE` 指定独立目录。在备份时退出应用并备份整个目录。
- 「设置 → 模型服务」或右侧「⋯ → 模型设置」选择 OpenAI Chat Completions、OpenAI Responses 或 Anthropic Messages，填 API 基址（如 `https://api.openai.com/v1`）和密钥。支持添加、编辑、启停和删除多个服务。获取列表后勾选需要的模型，「全选 / 全不选」只作用于搜索结果。也可以手动添加模型 ID。点「保存」后，服务、启停、已选模型和每个模型的偏好保存在当前工作区，重开及更换应用包后恢复。旧版仅在内存中保存的配置需重填一次。
- API Key 在 macOS 用钥匙串保存，在 Windows 用当前用户的 DPAPI 保护。不随作品导出。更换临时签名的 macOS 应用后，系统可能要求重新授权。也可临时设置 `OD_PROVIDER`（`openai`、`responses`、`anthropic`）、`OD_API_URL`（基址或完整接口）、`OD_MODEL`（逗号分隔）、`OD_API_KEY`。仅本机地址允许 HTTP 或空密钥。
- 输入框底部点击模型，可搜索或按服务分组切换。悬停模型行或点击右侧箭头，在旁边的子菜单直接选择该模型的上下文和推理强度。偏好按服务和模型分别保留，从下一次发送生效。窗口默认采用列表返回的容量，缺失时按 128K 估算。默认不指定思考强度；非默认值需要模型支持，对应服务可能拒绝。强度不能强制模型返回思考文本。
- 上下文窗口是本地估算预算，不会扩大模型实际容量。预留输出、工具、指令和图片空间后，超出预算时自动保留首末需求、最近能容纳的对话、选区、版本、工具回执和参考资料；必要时省略可重读的节点和历史读取。不会改动本地记录或额外请求模型。必要内容仍过大时，请减少引用或切换到更大窗口的模型。
- 默认每条消息最多 16 次生成，独立视觉复核另计。连接限时 20 秒，响应读取空闲限时 120 秒，单次模型请求限时 15 分钟，多次请求不共用倒计时。超时或到达上限不撤销已提交版本，不自动重发。
- 网关按上游 API 格式设置推理请求头：Anthropic Messages 使用 Claude Code 格式，OpenAI Chat Completions 和 Responses 使用 Codex 格式。获取模型列表时不发送客户端标识。无需另行设置，不改变鉴权、模型参数和输出预算。见[推理请求头](docs/adr/0012-inference-headers.md)。
- 模型列表请求只向填写的服务发送认证信息，不含设计内容。发送消息会将会话上下文、设计结构、预览和当前引用的资料传给选定服务。需要支持流式工具调用与图片输入的模型。不要把密钥写进仓库或发到会话。
- 在需求输入框用 ⌘V / Ctrl+V 粘贴截图。也可把 PNG、JPEG、UTF-8 的 TXT 或 Markdown 拖入工作台，或点「＋」多选。每个会话最多 6 个附件，发送前可移除；图片只有点缩略图旁的图层按钮才会放到画布或替换选中的图片。
- 会话按发生顺序显示回复、工具操作和版本。服务明确返回的思考文本在当前请求内临时预览，不写入历史或下一轮上下文；明确标记的推理摘要单独保留。展开操作可查看读取的对象或复核截图。发送时的附件记录保留在历史中；移除引用后，不会因历史缩略图而再次上传该附件。失败后「重新编辑」只回填空草稿，不会自动重发。
- 设计 Agent 可按需调用同一模型做独立视觉复核，会产生额外请求。复核只看用户需求、参考资料和指定版本的截图，不能调用编辑工具。复核期间发生修改时会丢弃过期结果。会话中可展开复核意见并回看当时版本；意见不代表作品已验收。
- 本机渲染会向设计 Agent 提示文字溢出，以及同一画板上被单个不透明色块完全遮挡的文字和遮挡对象。该检查不产生额外模型请求，不能代替对局部遮挡、图片、蒙版和对比度的视觉复核。见[文字遮挡反馈](docs/adr/0010-text-coverage.md)。
- ⌘/Ctrl + N 新建会话，⌘/Ctrl + O 打开作品，画布聚焦时 ⌘/Ctrl + D 复制选中对象。
- Enter 发送，Shift + Enter 换行，也可用 ⌘/Ctrl + Enter。生成时发送按钮原位变为停止，输入新要求后变为补充并继续；在输入区按 Esc 可以停止生成并保留草稿。宿主会先校验当前版本和选区，再停止原任务，用已提交的画布和同一会话重新开始；旧任务不能再写入。发送被拒绝时保留草稿。
- 画布工具条的「＋」创建画板，「T」添加文字。选中后可拖动或双击文字修改，输入框上方的选区菜单可复制、删除、缩放和对齐。圈定区域仅提供视觉上下文；勾选「仅改选区」才会限制编辑范围。历史记录中的版本可预览和恢复。
- 滚轮上下浏览，Shift + 滚轮横向平移，⌘（Windows 用 Ctrl）+ 滚轮以指针为中心缩放。触控板双指平移、捏合缩放。按住空格拖动或按住中键拖动可从任意对象上平移画布。直接拖动空白处平移，单击空白处取消选择，Shift 拖动空白处框选。单击缩放百分比适应窗口。生成期间同样可用。
- 可以让 Agent 对图片重新取景，例如「只保留右半边，完整显示在卡片里」。替换素材时保留相对裁剪范围和适配方式。裁剪不是打码：SVG、作品包和获准读取素材的 MCP 客户端仍可得到完整图片。仅分享可见结果请导出 PNG。
- 拖动时预览实际布局，松手提交一次，Esc 取消。预览不会写入历史、导出或 MCP；如果其他操作在拖动期间提交了新版本，请在新版本上重新拖动。
- 「演示」（F5）固定当前显示的版本；左右键切换画板，「并排对比」固定左边的方案，再选择右边的方案。也可先选两个画板中的对象再进入演示。F11 全屏，Esc 逐级返回，不改动画布视图。
- PNG、SVG 及 `.opendesign` 导出使用新文件名，不覆盖已有文件。通过 macOS Finder、应用内打开、拖入或将作品路径作为启动参数会**导入一份新作品**，不修改原文件，不导入历史、授权、会话或未使用的参考资料。

## MCP 交付

左下角「设置 → 外部 Agent（MCP）」打开 MCP 服务，复制配置到可信的本机客户端。默认关闭；开启期间只读跟随当前作品，切换作品后同一连接只能读取新作品，无需逐个配置。配置含临时令牌，关闭服务或退出应用即失效。不要将配置发到聊天或提交到版本库。

先用 `list_designs` 查 ID，调用 `get_design` 得到 revision，同一批 `get_nodes`、`get_styles`、`get_preview`、`get_asset` 读取都使用该版本。下一批重新读取最新 revision，再通过 `get_changes` 对比。授权前的历史版本不可读。用 `get_components` 查询定义、实例与覆盖。对象坐标为解析布局后的父级局部坐标，含 `/` 的 ID 是只读实例后代。详见 [布局与组件](docs/adr/0002-design-projection.md)。

`get_styles` 的文字条目包含 `text.metrics`，给出本机排版后的行数、首行基线、字形边界和实际绘制偏移。基线和边界以文字框左上角为原点，已包含偏移，不要重复叠加。换设备或缺少字体可能导致排版差异，可用同一版本的 `get_preview` 对照。

## 验证和本机测试包

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --release --locked -p desktop-ui --example stage_probe
```

最后一项会打开万节点测试窗口，请在有 GPU 的桌面保持窗口可见。默认预热 30 帧，采集 300 个间隔，限时 60 秒。命令末尾加 `-- --long --live-edits` 可采集 3,000 个间隔（限时 240 秒），后台每次等待 200 ms 后修改一个对象；加 `--vector` 可关闭移动纹理缓存做对照。这只测画布路径，不含磁盘或模型延迟。Skia 缓存峰值不代表全部显存。

应用帧间隔 P95 目标为 16.7 ms，提交耗时不是显示耗时。macOS 另按 Metal 实际显示时间计算 P95，遮挡、未显示、回调缺失或超预算时不通过；Windows 目前只测应用侧。通过 `OD_LAYOUT_CAPTURES` 指定已有目录可保存布局测试截图。离屏测试把同一场景绘制到预留画布，仅验证软件投影和交互，不替代 GPU 合成测试。

macOS 工作台、演示和探针共用[画布提交节奏与实测记录](docs/metal-pacing.md)。窗口被完全遮挡后暂停提交，恢复时只绘制最新状态；测量期间出现遮挡的结果仍然无效。

- macOS：执行 `packaging/macos.sh`，在 `target/packaging` 下生成本机架构的临时签名 DMG，仅供本机测试，未公证。退出旧版本后替换应用即可升级；移除应用不会删除本地工作区。用 `python3 tests/desktop/finder.py target/packaging/OpenDesign-$(uname -m).dmg` 在临时副本和独立工作区测试冷启动、运行中打开和损坏文件隔离。
- Windows x64：安装 Python 3 和 Inno Setup 6 后，在 PowerShell 执行 `./packaging/windows.ps1`。目标是当前用户安装，卸载保留工作区。尚需 Windows 实机验证。
- 两平台脚本都从本机构建产物收集第三方声明。CI 不替代真实的窗口合成、输入法、跨屏、性能与产品验收。

当前阶段：已用独立进程和本机模拟模型测试生成、停止、按版本复核与只读交付。工作台框架待双平台验证。真实模型的四类作品质量尚未验收。见 [ADR-0001](docs/adr/0001-native-design-host.md)。

### MCP 页面交付对照

测试通过独立的 `od-mcp` 读取 Folio 测试作品，按同一 revision 收集结构、样式、组件及预览。根据这些数据实现的[静态页面](tests/handoff/index.html)不参与桌面构建。以下可选对照需要本机 Chrome、Python 3、Playwright 和 Pillow：

```sh
out=$(mktemp -d)
OD_HANDOFF_CAPTURE="$out/folio.json" cargo test --locked -p od-mcp --test handoff web_design
python3 tests/handoff/verify.py "$out/folio.json" "$out/browser.png"
```

在 1120 × 800、1× 下检查 26 个布局锚点（误差 ≤ 1 px）、全部文本、表格和组件复用。另记录 RGB 平均绝对误差及任一通道误差超过 16 的像素占比，字体与栅格化会影响结果。该样例验证读取与静态还原，不验证在线模型创作或自动生成业务逻辑。

### 真实模型验收（可选，可能计费）

默认测试不会调用线上模型。设置上文的模型环境变量后，每次只运行指定用例（`web`、`mobile`、`logo` 或 `poster`）。使用列表第一个模型，向该服务发送测试需求、设计结构和预览。海报还需要 `OD_POSTER_IMAGE` 指定一张允许外发的图片。

```sh
OD_LIVE_DESIGN=1 cargo test --locked -p od-agent --test live_design -- --ignored --exact web --nocapture
```

每个用例在 `target/acceptance` 的新目录中保存测试工作区、初版与修改版 PNG、SVG 和可编辑作品。检查单一画板、分类对象、文字溢出、最终版本复核记录、选区修改、撤销重做、重启和重新导入。目录含会话内容，不要提交或直接分享。通过只证明这些检查成立；还要对照[四类作品质量标准](docs/product-and-architecture.md)人工评审两版成品，不能把存在复核记录当成视觉合格。
