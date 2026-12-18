use super::*;
use design_api::{IconPlacement, InputError, MAX_ICONS};

pub(super) fn append(edit: &mut Edit, icons: Vec<IconPlacement>) -> Result<()> {
    ensure!(
        icons.len() <= MAX_ICONS,
        InputError {
            path: "edit.icons".into(),
            message: "Split icons across smaller batches.".into(),
            expected: format!("at most {MAX_ICONS} icons"),
            actual: icons.len().to_string(),
        }
    );
    for icon in icons {
        let source = icon.icon.source();
        let d = graphics::icon_path(source, icon.size);
        let size = f32::from(icon.size.get());
        edit.put.push(Node {
            id: icon.id,
            name: source.name().into(),
            parent: Some(icon.parent),
            x: icon.x,
            y: icon.y,
            z: icon.z,
            width: size,
            height: size,
            fill: icon.fill,
            radius: 0.,
            content: Content::Path { d, combine: vec![] },
            appearance: Default::default(),
            layout: Default::default(),
            styles: Default::default(),
        });
    }
    Ok(())
}
