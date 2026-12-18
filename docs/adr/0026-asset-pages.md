# ADR-0026 · MCP 只读素材分页

状态：接受。补充 ADR-0007，扩展现有 get_asset 可选参数，不改变文档 V1、工作区和传输上限。

- 旧请求仍直接返回小于 8 MiB 的完整 PNG 或路径节点的 SVG。先前无法传输的 8–16 MiB PNG 默认返回第一页。指定非负整数 offset 时任何 PNG 都按字节分页，SVG 不接受偏移。旧宿主会拒绝新增字段，客户端与宿主应配套更新。
- 每页最多 1.5 MiB 原始字节，沿用文本 JSON 和 structuredContent 的双通道返回。字段为 design_id、revision、id、mimeType、encoding、total_bytes、offset、next_offset 和 data。每页单独解码 Base64，不把片段作为可显示图片。末页 next_offset 为 null；偏移达到或超过总长度则报错。
- 每次读取都重新验证授权范围、固定版本的可见图片引用和完整素材摘要。偏移不是授权凭证。切换作品、撤销授权、素材损坏或版本不可用时不返回片段；不要跨版本续传。
