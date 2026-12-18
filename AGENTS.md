# OpenDesign 原生工程

使用简体中文。产品目标见 docs/product-and-architecture.md，已接受边界见 docs/adr/。目标不等于实现现状。
在仓库根目录使用 Cargo Workspace。禁止引入旧产品、WebView 兼容实现或双写文档。
内核保持纯 Rust 且独立于工作台、Skia、模型和 MCP；重用单一编辑入口和版本化类型契约。操作前校验来源、作用域、版本和资源预算，失败与取消必须可见。
宿主保管凭据，敏感内容禁止写入源码、日志、导出和测试数据。模型调用需由用户显式配置。外部 Agent 只读。
每次变更运行相关测试；交付前检查 cargo fmt --all -- --check、cargo clippy --workspace --all-targets --locked -- -D warnings 和 cargo test --workspace --locked。
macOS 和 Windows 都是一级平台，各自需要原生构建、安装和产品 smoke。交叉编译不是实机验证。不能将未覆盖场景视作通过。
遵循小模块原则：单个文件不超过 500 行，函数不超过 50 行。使用 Conventional Commits，按职责提交。
