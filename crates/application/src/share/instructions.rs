use super::*;
use design_api::read::{HANDOFF, WEB_LAYOUT};

impl Access {
    pub fn setup_prompt(&self) -> Result<String> {
        Ok(format!(
            "请为当前客户端配置本机只读 MCP 服务 opendesign，使用 stdio 启动 `{}`，无需参数。仅为此服务设置环境变量 `OD_MCP_ENDPOINT`，值为 `{}`。如已有同名服务，请整体替换该条目，保留其他服务。重新加载后调用 list_designs 验证；若不能自动配置，请告诉我手动步骤。\n\n{HANDOFF}",
            Self::executable()?.display(),
            self.endpoint.display()
        ))
    }
}

pub fn design_prompt(design: &str) -> String {
    format!(
        "请通过 OpenDesign MCP 读取作品 design_id={design} 的最新版本，不要改用其他作品。{HANDOFF}\n\n在画板尺寸下还原原稿的文字、布局、配色、字体、图标和效果。{WEB_LAYOUT}\n完成后与画板预览逐一比较，说明实测尺寸、差异和未验证项。"
    )
}
