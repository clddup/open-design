# ADR-0012 · 按上游协议匹配推理请求头

状态：接受。补充 ADR-0003。

内置 Agent 使用 Rig，没有外部 CLI 入站请求。参照 issue-webhooks 的 API Key 转发路径，生成与视觉复核直接按当前任务的上游协议选择兼容头，不根据域名或模型名猜测，不新增配置或改变原凭据作用域。

- Anthropic Messages：采用本地隔离验证的 `claude-cli/2.1.322 (external, sdk-cli)` 和 `X-App: cli`。
- OpenAI Chat Completions 与 Responses：采用 `codex-app-server/0.169.0 (系统; 架构)`，不附加宿主 Originator、终端占位符或项目名。不使用 ChatGPT 账号适配器专用的 codex-tui 头。
- 以上为固定兼容样本，运行时不查找或启动 CLI，不读取其账号。模型列表不发送这些身份头。认证、API 版本及功能头仍由对应协议负责。禁止任意透传，不在失败后换身份重发。
