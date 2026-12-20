use super::*;
use design_api::read::List;
use std::collections::HashSet;
use storage::DesignEntry;

const PAGE: usize = 64;
const NOT_FOUND: &str = "design_not_found: call list_designs and use design_id, not an artboard ID. For another design select 全部作品 in OpenDesign MCP settings or open the intended design. Do not guess.";

impl Scope {
    fn entries(&self, store: &Store) -> Result<Vec<DesignEntry>> {
        store.design_catalog(self.workspace.is_none().then_some(&self.design))
    }

    pub(super) fn list(&self, store: &Store, args: &List) -> Result<Value> {
        if !self.application {
            let revision = store.revision(&self.design)?;
            let items = if args.offset == 0 {
                vec![json!({"design_id":self.design,"revision":revision,"artboard":self.board})]
            } else {
                vec![]
            };
            return Ok(json!({"designs":items,"next_offset":null,"scope":"grant"}));
        }
        let query = args.query.as_deref().unwrap_or_default().trim();
        ensure!(query.len() <= 512, "query exceeds 512 bytes");
        let needle = query.to_lowercase();
        let entries = self.entries(store)?;
        let mut seen = HashSet::new();
        let mut matches = entries
            .iter()
            .filter(|e| {
                (needle.is_empty()
                    || e.title.to_lowercase().contains(&needle)
                    || e.design.contains(&needle)
                    || e.conversation.contains(&needle))
                    && seen.insert(&e.design)
            })
            .skip(args.offset);
        let designs:Vec<_>=matches.by_ref().take(PAGE).map(|e| {
            let aliases:Vec<_>=entries.iter().filter(|other|other.design==e.design && other.conversation!=e.conversation).take(16)
                .map(|a|json!({"session_id":a.conversation,"name":a.title})).collect();
            json!({"design_id":e.design,"name":e.title,"session_id":e.conversation,"revision":e.revision,
                "active":e.design==self.design,"other_sessions":aliases})
        }).collect();
        let next = matches.next().map(|_| args.offset + PAGE);
        let scope = if self.workspace.is_some() {
            "workspace"
        } else {
            "current"
        };
        Ok(
            json!({"designs":designs,"next_offset":next,"scope":scope,"active_design_id":self.design}),
        )
    }

    pub(super) fn select(&self, store: &Store, selector: Option<&str>) -> Result<(Self, u64)> {
        let selector = selector.unwrap_or(&self.design);
        ensure!(
            !selector.trim().is_empty() && selector.len() <= 512,
            "invalid design_id"
        );
        if !self.application {
            ensure!(
                selector == self.design,
                "This grant is for one design. Use design_id from list_designs."
            );
            return Ok((self.clone(), store.revision(&self.design)?));
        }
        let entries = self.entries(store)?;
        let entry = resolve(&entries, selector)?;
        let mut selected = self.clone();
        selected.design.clone_from(&entry.design);
        if let Some(revisions) = &self.workspace {
            // Designs created after the grant have no pre-grant history.
            selected.start = revisions.get(&entry.design).copied().unwrap_or_default();
        }
        Ok((selected, entry.revision))
    }
}

fn resolve<'a>(entries: &'a [DesignEntry], selector: &str) -> Result<&'a DesignEntry> {
    if let Some(entry) = entries
        .iter()
        .find(|e| e.design == selector || e.conversation == selector)
    {
        return Ok(entry);
    }
    // An unavailable ID must never redirect a handoff to a similarly named design.
    ensure!(Uuid::parse_str(selector).is_err(), "{NOT_FOUND}");
    let mut matched = entries.iter().filter(|e| e.title == selector);
    let first = matched.next().context(NOT_FOUND)?;
    ensure!(
        matched.all(|e| e.design == first.design),
        "ambiguous_design: multiple designs have this title. Use list_designs with query and ask which design_id to use."
    );
    Ok(first)
}
