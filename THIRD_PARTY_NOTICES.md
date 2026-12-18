# OpenDesign 第三方组件

直接依赖来自 crates.io，校验和及传递依赖版本以 Cargo.lock 为准。
本机测试包在构建时从本机目标的 Cargo 元数据和 crate 文件收集许可证、版权与 NOTICE，
并加入 rust-skia 构建输出的 LICENSE_SKIA。收集结果不替代发行前的完整授权核对，
尤其是原生静态链接库、只有仓库中才提供许可文本的依赖和字体。未随包分发系统字体。

| 直接依赖 | 固定版本 | 许可 |
|---|---|---|
| cpui | 0.4.0 | Apache-2.0，包含源自 Winc 的绘制层，保留 NOTICE |
| [cpui-icons](https://crates.io/crates/cpui-icons/0.4.0) | 0.4.0 | Apache-2.0，保留 LICENSE 与 NOTICE；内置线形图标由宿主转换为填充路径 |
| skia-safe | 0.159.0 | MIT；Skia 本体以 LICENSE_SKIA 为准 |
| raw-window-handle | 0.6.2 | MIT / Apache-2.0 / Zlib |
| objc2 | 0.6.5 | MIT |
| objc2-foundation | 0.3.2 | MIT |
| block2 | 0.6.2 | MIT |
| objc2-app-kit、objc2-core-foundation、objc2-core-graphics、objc2-core-services、objc2-metal、objc2-quartz-core | 0.3.2 | Zlib / Apache-2.0 / MIT |
| windows | 0.101.0 | MIT / Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys/0.61.2) | 0.61.2 | MIT / Apache-2.0 |
| [security-framework](https://crates.io/crates/security-framework/3.7.0) | 3.7.0 | MIT / Apache-2.0 |
| embed-resource（Windows 构建） | 3.0.12 | MIT |
| rusqlite | 0.44.0 | MIT，使用 bundled SQLite |
| [rig-core、rig-agent](https://github.com/0xPlaygrounds/rig) | 0.47.2 | MIT |
| [futures](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT / Apache-2.0 |
| reqwest | 0.12.28 | MIT / Apache-2.0 |
| tokio | 1.54.1 | MIT |
| schemars | 1.2.3 | MIT |
| [serde_path_to_error](https://github.com/dtolnay/path-to-error) | 0.1.20 | MIT / Apache-2.0 |
| serde、serde_json | 1.0.228、1.0.150 | MIT / Apache-2.0 |
| uuid、sha2 | 1.29.2、0.11.2 | MIT / Apache-2.0 |
| base64、tempfile、anyhow | 0.22.1、3.27.0、1.0.104 | MIT / Apache-2.0 |
