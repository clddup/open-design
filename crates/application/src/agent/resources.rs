use super::*;
use design_api::{Resource, Symbol};
use std::collections::{BTreeMap, BTreeSet};

fn images<'a>(doc: &'a Document, refs: &'a [storage::Attachment]) -> BTreeSet<&'a str> {
    let attachments = refs.iter().filter(|r| r.image).map(|r| r.digest.as_str());
    doc.nodes()
        .values()
        .filter_map(|n| match &n.content {
            Content::Image { asset, .. } => Some(asset.as_str()),
            _ => None,
        })
        .chain(attachments)
        .collect()
}

pub(super) fn canvas(doc: &Document, selected: &[String], refs: &[storage::Attachment]) -> Value {
    let boards:Vec<_>=doc.boards().take(128).map(|(n,_)|json!({
        "id":n.id,"name":n.name,"x":n.x,"y":n.y,"width":n.width,"height":n.height,
        "node_count":doc.rendered(Some(&n.id)).filter(|child|!child.id.contains('/')).count()
    })).collect();
    let layout_profiles: Vec<_> = doc
        .boards()
        .take(128)
        .map(|(board, _)| {
            json!({"id":board.id,"profile":design_api::layout_profile(board.width, board.height)})
        })
        .collect();
    let styles: BTreeSet<_> = doc
        .nodes()
        .values()
        .flat_map(|n| [&n.styles.color_from, &n.styles.text_from])
        .flatten()
        .collect();
    json!({"total_nodes":doc.nodes().len(),"artboards":boards,"truncated":doc.boards().count()>boards.len(),
    "layout_profiles":layout_profiles,
    "selection":selected,"components":doc.nodes().values().filter(|n|matches!(n.content,Content::Component)).count(),
    "styles":styles.len(),"assets":images(doc,refs).len()})
}

pub(super) fn list(
    doc: &Document,
    refs: &[storage::Attachment],
    kind: Resource,
    limit: Option<usize>,
    cursor: Option<String>,
) -> Result<Value> {
    let scope = ("get_resources", json!(kind));
    let cursor = cursor.as_deref();
    if matches!(kind, Resource::Images) {
        return query::page(
            doc,
            scope,
            limit,
            cursor,
            images(doc, refs)
                .into_iter()
                .map(|asset| json!({"asset":asset})),
        );
    }
    if matches!(kind, Resource::Colors) {
        let mut colors = BTreeMap::new();
        for n in doc
            .nodes()
            .values()
            .filter(|n| n.styles.color_from.is_none())
        {
            colors.entry(&n.fill).or_insert(&n.id);
        }
        return query::page(
            doc,
            scope,
            limit,
            cursor,
            colors
                .into_iter()
                .map(|(fill, id)| json!({"fill":fill,"id":id})),
        );
    }
    let rows = resource_nodes(doc, kind);
    query::page(doc, scope, limit, cursor, rows)
}

pub(super) fn icons(query: Option<String>, limit: Option<usize>) -> Result<Value> {
    let limit = limit.unwrap_or(Symbol::ALL.len().min(design_api::MAX_PAGE));
    ensure!(
        (1..=design_api::MAX_PAGE).contains(&limit),
        "limit must be 1-128"
    );
    let keyword = query
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .replace([' ', '-'], "_");
    let mut names: Vec<_> = Symbol::ALL
        .iter()
        .copied()
        .filter(|icon| {
            let aliases = match icon {
                Symbol::Lock | Symbol::ShieldCheck | Symbol::Key => {
                    "security password auth 安全 密码"
                }
                Symbol::User | Symbol::Users | Symbol::UserPlus => "person account 用户",
                Symbol::Search => "find magnifier 搜索",
                Symbol::Trash => "delete remove 删除",
                Symbol::Settings => "gear preferences 设置",
                _ => "",
            };
            json!(icon).as_str().is_some_and(|n| n.contains(&keyword)) || aliases.contains(&keyword)
        })
        .collect();
    let total = names.len();
    if !keyword.is_empty()
        && let Some(index) = names.iter().position(|icon| json!(icon) == keyword)
    {
        names[..=index].rotate_right(1);
    }
    names.truncate(limit);
    Ok(json!({"items":names,"truncated":total>limit}))
}

fn resource_nodes(doc: &Document, kind: Resource) -> impl Iterator<Item = Value> + '_ {
    doc.nodes()
        .values()
        .filter_map(move |n| match (kind, &n.content) {
            (Resource::Components, Content::Component) => {
                Some(json!({"id":n.id,"name":n.name,"width":n.width,"height":n.height}))
            }
            (Resource::Instances, Content::Instance { component, .. }) => {
                Some(json!({"id":n.id,"name":n.name,"component":component,"parent":n.parent}))
            }
            (
                Resource::Typography,
                Content::Text {
                    size,
                    bold,
                    typography,
                    ..
                },
            ) if n.styles.text_from.is_none() => {
                let mut style = json!(typography);
                style.as_object_mut()?.remove("spans");
                Some(json!({"id":n.id,"size":size,"bold":bold,"typography":style}))
            }
            _ => None,
        })
}
