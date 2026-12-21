use super::*;
use design_core::{Document, Edit};
use serde_json::json;

fn props(name: &str) -> &'static Value {
    &TOOLS.iter().find(|t| t.name == name).unwrap().parameters["properties"]
}

#[test]
fn layout_profile_scales_for_desktop_and_mobile_viewports() {
    let desktop = layout_profile(1440., 900.);
    assert_eq!(desktop["density"], "comfortable");
    assert_eq!(desktop["content_max_width"], 1200.);
    assert_eq!(desktop["font_sizes"]["heading"], 48);

    let mobile = layout_profile(375., 812.);
    assert_eq!(mobile["density"], "compact");
    assert_eq!(mobile["content_max_width"], 343.);
    assert_eq!(mobile["font_sizes"]["heading"], 32);
}

fn build(nodes: Value) -> anyhow::Result<Edit> {
    let Tool::Create { nodes, .. } = Tool::parse("create", json!({"nodes":nodes}))? else {
        unreachable!()
    };
    create(&Document::default(), nodes, |_, size| {
        format!("M0 0L{size} 0")
    })
}

fn patch(doc: &Document, updates: Value) -> anyhow::Result<Edit> {
    let Tool::Update { updates, .. } = Tool::parse("update", json!({"updates":updates}))? else {
        unreachable!()
    };
    update(doc, updates)
}

#[test]
fn only_patch_objects_are_partial_not_new_objects_or_array_entries() {
    let new = &props("create")["nodes"]["items"];
    let patch = &props("update")["updates"]["items"];
    assert_eq!(patch["required"], json!(["id"]));
    for pointer in [
        "/properties/crop",
        "/properties/appearance/properties/stroke",
        "/properties/appearance/properties/shadow",
    ] {
        assert!(new.pointer(pointer).unwrap()["required"].is_array());
        assert!(patch.pointer(pointer).unwrap().get("required").is_none());
    }
    let g = "/properties/appearance/properties/gradient/anyOf/0";
    let full = new.pointer(g).unwrap()["oneOf"].as_array().unwrap();
    let partial = patch.pointer(g).unwrap()["anyOf"].as_array().unwrap();
    assert_eq!(partial.len(), 2);
    for (a, b) in full.iter().zip(partial) {
        assert!(a["required"].is_array());
        assert!(b.get("required").is_none());
        assert_eq!(a["properties"]["stops"], b["properties"]["stops"]);
        assert_eq!(
            b["properties"]["stops"]["items"]["required"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}

#[test]
fn partial_image_and_paint_edits_preserve_unspecified_fields() -> anyhow::Result<()> {
    let mut doc = Document::default();
    let initial = build(json!([
        {"type":"artboard","id":"a","width":100,"height":100},
        {"type":"image","id":"photo","parent":"a","width":50,"height":50,"asset":"a".repeat(64),
         "crop":{"left":0,"top":0.25,"right":1,"bottom":0.75}},
        {"type":"rectangle","id":"r","parent":"a","width":40,"height":30,"appearance":{
         "stroke":{"color":"#123456","width":1},"shadow":{"x":1,"y":2,"sigma":4,"color":"#000000"},
         "gradient":{"kind":"linear","from":[0,0],"to":[1,0],"stops":[{"offset":1,"color":"#FFFFFF"}]}}}
    ]))?;
    doc.apply(0, &initial)?;
    let changes = patch(
        &doc,
        json!([
            {"id":"photo","crop":{"left":0.125}},
            {"id":"r","appearance":{"stroke":{"width":3},"shadow":{"y":6},"gradient":{"stops":[{"offset":1,"color":"#00FF00"}]}}}
        ]),
    )?;
    doc.apply(1, &changes)?;
    let photo = json!(doc.nodes()["photo"]);
    assert_eq!(
        photo["content"]["crop"],
        json!({"left":0.125,"top":0.25,"right":1.0,"bottom":0.75})
    );
    let paint = json!(doc.nodes()["r"].appearance);
    assert_eq!(paint["stroke"], json!({"width":3.0,"color":"#123456"}));
    assert_eq!(
        paint["shadow"],
        json!({"x":1.0,"y":6.0,"sigma":4.0,"color":"#000000"})
    );
    assert_eq!(paint["gradient"]["to"], json!([1.0, 0.0]));
    assert_eq!(paint["gradient"]["stops"][0]["color"], "#00FF00");
    incomplete_styles_fail(&doc)
}

fn incomplete_styles_fail(doc: &Document) -> anyhow::Result<()> {
    for (update, field) in [
        (
            json!({"id":"a","appearance":{"stroke":{"width":2}}}),
            "appearance.stroke.color",
        ),
        (
            json!({"id":"r","appearance":{"gradient":{"kind":"radial"}}}),
            "appearance.gradient.center",
        ),
        (
            json!({"id":"r","appearance":{"gradient":{"stops":[{"offset":1}]}}}),
            "appearance.gradient.stops[0].color",
        ),
    ] {
        let err = patch(doc, json!([update]))
            .unwrap_err()
            .downcast::<InputError>()?;
        assert_eq!(err.path, format!("update.updates[0].{field}"));
    }
    Ok(())
}

#[test]
fn nested_failures_retain_original_field_paths() {
    let err=build(json!([
        {"id":"a","type":"artboard","width":10,"height":10,"layout":{"stack":{"padding":[1,2]}}},
        {"id":"b","type":"artboard","width":10,"height":10,"appearance":{"gradient":{"kind":"conic"}}},
        {"id":"c","type":"artboard","width":10,"height":10,"appearance":{"shadow":{"sigma":"wide","color":"#000000","x":1,"y":1}}},
        {"id":"d","type":"image","parent":"a","width":10,"height":10,"asset":"f".repeat(64),"crop":{"top":0,"left":0,"bottom":1}},
        {"id":"e","type":"artboard","width":10,"height":10,"appearance":{"gradient":{"kind":"linear","from":[0,0],"to":[1,1],"stops":[{"offset":"end","color":"#FFFFFF"}]}}},
        {"id":"f","type":"artboard","width":10,"height":10,"styles":{"color_from":5}},
        {"id":"g","type":"artboard","width":10,"height":10,"appearance":{"stroke":{"width":1,"color":"blue"}}}
    ])).unwrap_err().downcast::<InputError>().unwrap();
    let issues: Vec<_> = std::iter::once(&err)
        .chain(&err.related)
        .map(|e| e.path.as_str())
        .collect();
    assert_eq!(
        issues,
        [
            "create.nodes[0].layout.stack.padding",
            "create.nodes[1].appearance.gradient.kind",
            "create.nodes[2].appearance.shadow.sigma",
            "create.nodes[3].crop.right",
            "create.nodes[4].appearance.gradient.stops[0].offset",
            "create.nodes[5].styles.color_from",
            "create.nodes[6].appearance.stroke.color"
        ]
    );
    assert_eq!(err.expected, "4 items");
}

#[test]
fn icons_accept_consistent_square_sizes_and_search_as_paths() {
    let types = props("search_nodes")["types"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert!(!types.contains(&json!("icon")) && types.contains(&json!("path")));
    assert!(
        props("create")["nodes"]["items"]["properties"]["type"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("icon"))
    );
    let err = Tool::parse("search_nodes", json!({"types":["text","icon"]})).unwrap_err();
    assert_eq!(err.path, "search_nodes.types[1]");
    assert!(err.expected.contains("path"));
    let icon = |data: Value| {
        let mut node = json!({"id":"x","type":"icon","parent":"a","icon":"lock"});
        node.as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        build(json!([node]))
    };
    for (args, edge) in [
        (json!({}), 24.),
        (json!({"size":20}), 20.),
        (json!({"width":12}), 12.),
        (json!({"height":10}), 10.),
        (json!({"size":16,"width":16,"height":16}), 16.),
    ] {
        let n = icon(args).unwrap().put.remove(0);
        assert_eq!((n.width, n.height), (edge, edge));
        assert!(matches!(n.content, design_core::Content::Path { .. }));
    }
    for (args, key) in [
        (json!({"size":0}), "size"),
        (json!({"width":1.5}), "width"),
        (json!({"size":65536}), "size"),
        (json!({"width":12,"height":10}), "height"),
        (json!({"d":"M0 0"}), "d"),
    ] {
        let err = icon(args).unwrap_err().downcast::<InputError>().unwrap();
        assert_eq!(err.path, format!("create.nodes[0].{key}"));
    }
}

#[test]
fn query_bounds_and_positional_structs_fail_at_the_offending_field() {
    for (name, value, path) in [
        ("get_tree", json!({"limit":0}), "limit"),
        ("search_icons", json!({"limit":129}), "limit"),
        (
            "get_resources",
            json!({"kind":"colors","limit":129}),
            "limit",
        ),
        ("search_nodes", json!({"fields":vec!["id";17]}), "fields"),
        ("search_nodes", json!({"query":"a".repeat(4097)}), "query"),
        ("inspect", json!({"ids":vec!["x";65]}), "ids"),
        (
            "inspect",
            json!({"ids":["a"],"include":vec!["source";17]}),
            "include",
        ),
        ("review", json!({"ids":vec!["x";5]}), "ids"),
        (
            "review",
            json!({"ids":["a"],"focus":["a","字".repeat(86)]}),
            "focus[1]",
        ),
        (
            "guidance",
            json!({"domain":"mobile","topic":"字".repeat(86)}),
            "topic",
        ),
        ("preview", json!({"id":"x","region":[0,0,1,1]}), "id"),
        ("preview", json!({"max_size":63}), "max_size"),
        ("preview", json!({"max_size":1921}), "max_size"),
    ] {
        assert_eq!(
            Tool::parse(name, value).unwrap_err().path,
            format!("{name}.{path}")
        );
    }
    for n in [64, 1920] {
        assert!(Tool::parse("preview", json!({"max_size":n})).is_ok());
    }
}

#[test]
fn writes_reject_positional_structs_and_empty_labels() {
    for (name, value, path) in [
        (
            "duplicate",
            json!({"source":"a","position":[1,2]}),
            "position",
        ),
        (
            "duplicate",
            json!({"source":"a","overrides":[["x",null,"hi"]]}),
            "overrides[0]",
        ),
        ("delete", json!({"ids":["x"],"label":"  "}), "label"),
        (
            "update",
            json!({"updates":[{"id":"a","appearance":{"stroke":["#123456",1]}}]}),
            "updates[0].appearance.stroke",
        ),
    ] {
        assert_eq!(
            Tool::parse(name, value).unwrap_err().path,
            format!("{name}.{path}")
        );
    }
}
