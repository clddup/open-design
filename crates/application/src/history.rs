use super::*;

pub(super) const THUMBNAIL_LIMIT: usize = 32;

// Only the visible conversation stays cached. Each snapshot owns a stable list;
// appending while the UI is reading copies pointers, not earlier message bodies.
#[derive(Default)]
pub(super) struct History {
    conversation: String,
    cursor: i64,
    pub messages: Arc<Vec<Arc<Message>>>,
    pub images: Vec<String>,
}

impl History {
    pub fn refresh(&mut self, store: &Store, id: &str) -> Result<()> {
        if self.conversation != id {
            *self = Self {
                conversation: id.to_owned(),
                ..Default::default()
            };
        }
        let (cursor, added) = store.messages_after(id, self.cursor)?;
        if added.is_empty() {
            return Ok(());
        }
        for msg in &added {
            for file in msg.references.iter().rev().filter(|file| file.image) {
                self.images.retain(|key| key != &file.digest);
                self.images.insert(0, file.digest.clone());
                self.images.truncate(THUMBNAIL_LIMIT);
            }
        }
        Arc::make_mut(&mut self.messages).extend(added.into_iter().map(Arc::new));
        self.cursor = cursor;
        Ok(())
    }
}

#[test]
fn thumbnail_order_is_newest_message_first_but_preserves_each_batch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let id = store.create(None)?;
    let image = |i: usize| storage::Attachment {
        digest: storage::digest(&i.to_be_bytes()),
        name: format!("{i}.png"),
        image: true,
    };
    let mut history = History::default();
    for i in 0..=THUMBNAIL_LIMIT {
        store.capture(&id, &[image(i)])?;
    }
    history.refresh(&store, &id)?;
    assert!(!history.images.contains(&image(0).digest));
    store.capture(&id, &[image(1), image(0)])?;
    history.refresh(&store, &id)?;
    assert_eq!(history.images.len(), THUMBNAIL_LIMIT);
    assert_eq!(
        history.images[..3],
        [
            image(1).digest,
            image(0).digest,
            image(THUMBNAIL_LIMIT).digest
        ]
    );
    assert!(!history.images.contains(&image(2).digest));
    let second = store.create(None)?;
    history.refresh(&store, &second)?;
    assert!(history.images.is_empty() && history.messages.is_empty());
    Ok(())
}
