use cpui::Ui;

#[derive(Debug, PartialEq)]
enum Block {
    Paragraph(String),
    Heading(String),
    ListItem { marker: String, text: String },
    Code(String),
}

#[derive(Debug, PartialEq)]
enum RunKind {
    Plain,
    Bold,
    Italic,
    Code,
}

#[derive(Debug, PartialEq)]
struct Run {
    kind: RunKind,
    text: String,
}

pub(super) fn render(ui: &mut Ui<'_>, body: &str) {
    let blocks = blocks(body);
    ui.column().w_fill().gap(4).children(|ui| {
        for block in &blocks {
            match block {
                Block::Paragraph(text) => paragraph(ui, text, false),
                Block::Heading(text) => paragraph(ui, text, true),
                Block::ListItem { marker, text } => {
                    let marker = if matches!(marker.as_str(), "-" | "*" | "+") {
                        "•"
                    } else {
                        marker
                    };
                    let mut runs = inline_runs(text);
                    runs.insert(
                        0,
                        Run {
                            kind: RunKind::Plain,
                            text: format!("{marker} "),
                        },
                    );
                    rich_line(ui, &runs, false);
                }
                Block::Code(text) => {
                    ui.rich_text::<()>(|t| {
                        t.code(text);
                    })
                    .text_size(13)
                    .line_height(21)
                    .selectable();
                }
            }
        }
    });
}

fn paragraph(ui: &mut Ui<'_>, text: &str, heading: bool) {
    rich_line(ui, &inline_runs(text), heading);
}

fn rich_line(ui: &mut Ui<'_>, runs: &[Run], heading: bool) {
    ui.rich_text::<()>(|t| {
        for run in runs {
            match run.kind {
                RunKind::Plain if heading => {
                    t.bold(&run.text);
                }
                RunKind::Plain => {
                    t.text(&run.text);
                }
                RunKind::Bold => {
                    t.bold(&run.text);
                }
                RunKind::Italic => {
                    t.italic(&run.text);
                }
                RunKind::Code => {
                    t.code(&run.text);
                }
            }
        }
    })
    .text_size(if heading { 14 } else { 13 })
    .line_height(21)
    .selectable();
}

fn blocks(body: &str) -> Vec<Block> {
    let mut result = Vec::new();
    let mut paragraph = Vec::new();
    let mut code = Vec::new();
    let mut in_code = false;

    for raw in body.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim_start().starts_with("```") {
            if in_code {
                result.push(Block::Code(code.join("\n")));
                code.clear();
                in_code = false;
            } else {
                flush_paragraph(&mut result, &mut paragraph);
                in_code = true;
            }
            continue;
        }
        if in_code {
            code.push(line.to_owned());
        } else if line.trim().is_empty() {
            flush_paragraph(&mut result, &mut paragraph);
        } else if let Some((marker, text)) = list_item(line) {
            flush_paragraph(&mut result, &mut paragraph);
            result.push(Block::ListItem { marker, text });
        } else if let Some(text) = heading(line) {
            flush_paragraph(&mut result, &mut paragraph);
            result.push(Block::Heading(text));
        } else {
            paragraph.push(line.to_owned());
        }
    }

    if in_code {
        result.push(Block::Code(code.join("\n")));
    } else {
        flush_paragraph(&mut result, &mut paragraph);
    }
    result
}

fn flush_paragraph(result: &mut Vec<Block>, lines: &mut Vec<String>) {
    if !lines.is_empty() {
        result.push(Block::Paragraph(lines.join("\n")));
        lines.clear();
    }
}

fn heading(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let count = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    (count > 0 && count <= 6 && trimmed.as_bytes().get(count) == Some(&b' '))
        .then(|| trimmed[count + 1..].to_owned())
}

fn list_item(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    for marker in ["-", "*", "+"] {
        if let Some(text) = trimmed
            .strip_prefix(marker)
            .and_then(|text| text.strip_prefix(' '))
        {
            return Some((marker.to_owned(), text.to_owned()));
        }
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && trimmed.as_bytes().get(digits) == Some(&b'.')
        && trimmed.as_bytes().get(digits + 1) == Some(&b' ')
    {
        return Some((
            trimmed[..digits + 1].to_owned(),
            trimmed[digits + 2..].to_owned(),
        ));
    }
    None
}

fn inline_runs(text: &str) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut plain_start = 0;
    let mut pos = 0;
    while pos < text.len() {
        let Some((delimiter, kind)) = delimiter_at(text, pos) else {
            pos += text[pos..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let content_start = pos + delimiter.len();
        let Some(end) = text[content_start..].find(delimiter) else {
            pos = content_start;
            continue;
        };
        let end = content_start + end;
        if end == content_start || !valid_close(text, end, delimiter) {
            pos = content_start;
            continue;
        }
        push_plain(&mut runs, &text[plain_start..pos]);
        runs.push(Run {
            kind,
            text: text[content_start..end].to_owned(),
        });
        pos = end + delimiter.len();
        plain_start = pos;
    }
    push_plain(&mut runs, &text[plain_start..]);
    runs
}

fn delimiter_at(text: &str, pos: usize) -> Option<(&str, RunKind)> {
    let rest = &text[pos..];
    if rest.starts_with("**") || rest.starts_with("__") {
        return Some((&rest[..2], RunKind::Bold));
    }
    if rest.starts_with('`') {
        return Some(("`", RunKind::Code));
    }
    if (rest.starts_with('*') || rest.starts_with('_')) && !preceded_by_word(text, pos) {
        return Some((&rest[..1], RunKind::Italic));
    }
    None
}

fn valid_close(text: &str, pos: usize, delimiter: &str) -> bool {
    let next = pos + delimiter.len();
    !text[next..]
        .chars()
        .next()
        .is_some_and(|char| char.is_alphanumeric() && delimiter == "_")
}

fn preceded_by_word(text: &str, pos: usize) -> bool {
    text[..pos]
        .chars()
        .next_back()
        .is_some_and(|char| char.is_alphanumeric())
}

fn push_plain(runs: &mut Vec<Run>, text: &str) {
    if !text.is_empty() {
        runs.push(Run {
            kind: RunKind::Plain,
            text: text.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paragraphs_headings_lists_and_code_fences() {
        assert_eq!(
            blocks(
                "# 标题\n\n正文第一行\n正文第二行\n\n- 第一项\n2. 第二项\n\n```\nlet x = 1;\n```"
            ),
            vec![
                Block::Heading("标题".into()),
                Block::Paragraph("正文第一行\n正文第二行".into()),
                Block::ListItem {
                    marker: "-".into(),
                    text: "第一项".into()
                },
                Block::ListItem {
                    marker: "2.".into(),
                    text: "第二项".into()
                },
                Block::Code("let x = 1;".into()),
            ]
        );
    }

    #[test]
    fn parses_emphasis_and_keeps_unclosed_markers() {
        assert_eq!(
            inline_runs("**IP 管理**：`/v1` 与 *状态*"),
            vec![
                Run {
                    kind: RunKind::Bold,
                    text: "IP 管理".into()
                },
                Run {
                    kind: RunKind::Plain,
                    text: "：".into()
                },
                Run {
                    kind: RunKind::Code,
                    text: "/v1".into()
                },
                Run {
                    kind: RunKind::Plain,
                    text: " 与 ".into()
                },
                Run {
                    kind: RunKind::Italic,
                    text: "状态".into()
                },
            ]
        );
        assert_eq!(
            inline_runs("未闭合 **粗体"),
            vec![Run {
                kind: RunKind::Plain,
                text: "未闭合 **粗体".into()
            }]
        );
    }
}
