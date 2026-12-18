use super::*;
use design_core::{Document, Edit, MAX_BATCH, MAX_COORD, MAX_SIZE, MIN_SIZE, Node};
use serde::de::{self, value::MapAccessDeserializer};

#[derive(Serialize, JsonSchema, Debug)]
#[serde(untagged)]
pub enum Changes {
    /// Add or replace complete nodes, or remove IDs.
    Batch(Edit<TextInput>),
    /// Move or resize existing nodes. Supply one entry per ID.
    Adjust(Vec<Adjustment>),
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Adjustment {
    id: String,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    x: Option<f32>,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    y: Option<f32>,
    #[schemars(range(min = MIN_SIZE, max = MAX_SIZE))]
    width: Option<f32>,
    #[schemars(range(min = MIN_SIZE, max = MAX_SIZE))]
    height: Option<f32>,
}

// Struct deserializers also accept positional arrays. Dispatch by JSON shape first
// so an adjustment can never be decoded as Edit's positional put/remove lists.
impl<'de> Deserialize<'de> for Changes {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(ChangesVisitor)
    }
}

struct ChangesVisitor;

impl<'de> de::Visitor<'de> for ChangesVisitor {
    type Value = Changes;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a put/remove object or a list of geometry adjustments")
    }

    fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Changes, M::Error> {
        Edit::deserialize(MapAccessDeserializer::new(map)).map(Changes::Batch)
    }

    fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Changes, S::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(AdjustmentObject)? {
            items.push(item);
        }
        Ok(Changes::Adjust(items))
    }
}

struct AdjustmentObject;

impl<'de> de::DeserializeSeed<'de> for AdjustmentObject {
    type Value = Adjustment;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Adjustment, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> de::Visitor<'de> for AdjustmentObject {
    type Value = Adjustment;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a geometry adjustment object")
    }

    fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Adjustment, M::Error> {
        Adjustment::deserialize(MapAccessDeserializer::new(map))
    }
}

impl Changes {
    pub fn into_edit(self, doc: &Document) -> anyhow::Result<Edit> {
        let items = match self {
            Self::Batch(batch) => return lettering::compile(batch),
            Self::Adjust(items) => items,
        };
        anyhow::ensure!(
            items.len() <= MAX_BATCH,
            design_core::BatchSizeError(items.len())
        );
        let mut put = Vec::with_capacity(items.len());
        let mut seen = std::collections::HashSet::new();
        for (index, change) in items.iter().enumerate() {
            if !seen.insert(&change.id) {
                return Err(InputError {
                    path: format!("edit.changes[{index}].id"),
                    message: "Combine adjustments for the same ID into one entry.".into(),
                    expected: "unique ID".into(),
                    actual: "duplicate ID".into(),
                }
                .into());
            }
            put.push(change.apply(doc, index)?);
        }
        Ok(Edit {
            put,
            remove: vec![],
        })
    }
}

impl Adjustment {
    fn apply(&self, doc: &Document, index: usize) -> Result<Node, InputError> {
        let path = format!("edit.changes[{index}]");
        let source = doc.nodes().get(&self.id).ok_or_else(|| InputError {
            path: format!("{path}.id"),
            message: "Use an existing source node ID. Inspect or browse to find it.".into(),
            expected: "existing node ID".into(),
            actual: "unknown ID".into(),
        })?;
        if [self.x, self.y, self.width, self.height]
            .iter()
            .all(Option::is_none)
        {
            return Err(InputError {
                path,
                message: "Supply at least one position or size value.".into(),
                expected: "x, y, width or height".into(),
                actual: "missing".into(),
            });
        }
        Ok(Node {
            x: self.x.unwrap_or(source.x),
            y: self.y.unwrap_or(source.y),
            width: self.width.unwrap_or(source.width),
            height: self.height.unwrap_or(source.height),
            ..source.clone()
        })
    }
}
