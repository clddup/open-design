use super::*;
use std::io::{ErrorKind, Write};

impl Format {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Png | Self::BoardPng(_) | Self::BoardsPng(_) => "png",
            Self::Svg | Self::BoardSvg(_) | Self::BoardsSvg(_) => "svg",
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
        let bytes = match format {
            Format::BoardsPng(ids) | Format::BoardsSvg(ids) => {
                return export_boards(&e.scene, &path, &ids, ext);
            }
            Format::Png => e.scene.png(8192)?,
            Format::Svg => e.scene.svg(),
            Format::BoardPng(id) => e.scene.board_png(&id, 8192)?,
            Format::BoardSvg(id) => e.scene.board_svg(&id)?,
            Format::Design => package::encode(&e.doc, &self.store)?,
        };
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
        let out = write_temp(folder, &bytes)?;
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

fn write_temp(folder: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut out = tempfile::NamedTempFile::new_in(folder).context("无法创建导出临时文件")?;
    out.write_all(bytes).context("无法写入导出内容")?;
    out.as_file().sync_all().context("无法保存导出内容")?;
    Ok(out)
}

impl Format {
    pub fn suggested_name(&self, scene: &Scene) -> String {
        let name = match self {
            Self::BoardPng(id) | Self::BoardSvg(id) => stem(scene.name(id).unwrap_or("画板")),
            _ => "Design".into(),
        };
        format!("{name}.{}", self.extension())
    }
}

// Layer names are untrusted document data, never a relative path or a device.
fn stem(name: &str) -> String {
    let mut safe = String::new();
    for c in name.chars() {
        if safe.len() + c.len_utf8() > 180 {
            break;
        }
        safe.push(if c.is_control() || "<>:\"/\\|?*".contains(c) {
            '_'
        } else {
            c
        });
    }
    let safe = safe.trim_matches([' ', '.']);
    if safe.is_empty() {
        return "画板".into();
    }
    let base = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || port.is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
    {
        format!("_{safe}")
    } else {
        safe.to_owned()
    }
}

fn export_boards(scene: &Scene, folder: &Path, ids: &[String], ext: &str) -> Result<()> {
    ensure!(folder.is_dir(), "请选择导出文件夹");
    ensure!(
        !ids.is_empty() && ids.len() <= scene.board_count(),
        "请选择有效画板"
    );
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        ensure!(
            seen.insert(id)
                && scene.board_index(id).and_then(|i| scene.board_id(i)) == Some(id.as_str()),
            "画板不存在或已重复选择"
        );
    }
    let mut counters = HashMap::new();
    for (index, id) in ids.iter().enumerate() {
        let name = stem(scene.name(id).context("画板不存在")?);
        let suffix = counters.entry(name.to_lowercase()).or_insert(1);
        let bytes = if ext == "png" {
            scene.board_png(id, 8192)
        } else {
            scene.board_svg(id)
        };
        bytes
            .and_then(|data| write_temp(folder, &data))
            .and_then(|out| save_unique(out, folder, &name, ext, suffix))
            .with_context(|| format!("导出「{name}」失败，已保存 {index}/{} 张", ids.len()))?;
    }
    Ok(())
}

fn save_unique(
    mut out: tempfile::NamedTempFile,
    folder: &Path,
    name: &str,
    ext: &str,
    suffix: &mut usize,
) -> Result<()> {
    loop {
        let file = if *suffix == 1 {
            format!("{name}.{ext}")
        } else {
            format!("{name} ({suffix}).{ext}")
        };
        *suffix += 1;
        match out.persist_noclobber(folder.join(file)) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => out = e.file,
            Err(e) => return Err(e.error).context("无法保存画板"),
        }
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
