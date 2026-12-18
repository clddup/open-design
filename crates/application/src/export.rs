use super::*;
use std::io::{ErrorKind, Write};

impl Format {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Png | Self::BoardPng(_) => "png",
            Self::Svg | Self::BoardSvg(_) => "svg",
            Self::Design => "opendesign",
        }
    }
}

impl Host {
    pub(super) fn export(&self, path: PathBuf, format: Format, confirmed: bool) -> Result<()> {
        ensure!(self.preview.is_none(), "请先退出历史预览");
        let e = self.editor();
        ensure!(!e.doc.nodes().is_empty(), "尚无作品");
        let ext = format.extension();
        let exact = path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext));
        let replace = confirmed && exact && replaceable(&path)?;
        let destination = if exact {
            path
        } else {
            path.with_extension(ext)
        };
        let folder = destination.parent().context("无效导出路径")?;
        let bytes = match format {
            Format::Png => e.scene.png(8192)?,
            Format::Svg => e.scene.svg(),
            Format::BoardPng(id) => e.scene.board_png(&id, 8192)?,
            Format::BoardSvg(id) => e.scene.board_svg(&id)?,
            Format::Design => package::encode(&e.doc, &self.store)?,
        };
        let mut out = tempfile::NamedTempFile::new_in(folder).context("无法创建导出临时文件")?;
        out.write_all(&bytes).context("无法写入导出内容")?;
        out.as_file().sync_all().context("无法保存导出内容")?;
        if replace {
            out.persist(destination)
                .map_err(|e| e.error)
                .context("无法替换文件")?;
        } else {
            out.persist_noclobber(destination).map_err(|e| {
                if e.error.kind() == ErrorKind::AlreadyExists {
                    anyhow::anyhow!("文件已存在，请在保存对话框中直接选择要替换的 .{ext} 文件")
                } else {
                    anyhow::Error::new(e.error).context("无法保存导出文件")
                }
            })?;
        }
        Ok(())
    }
}

fn replaceable(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.is_file(), "只能替换普通文件，请重新选择保存位置");
            ensure!(!meta.permissions().readonly(), "文件只读，请另存为其他文件");
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).context("无法检查保存位置"),
    }
}
