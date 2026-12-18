use super::*;
use skia_safe::{EncodedImageFormat, surfaces};

fn photo() -> Vec<u8> {
    let mut surface = surfaces::raster_n32_premul((1800, 1600)).unwrap();
    let mut pixels = surface.canvas().peek_pixels().unwrap();
    // Opaque, deterministic noise stays above 8 MiB after PNG normalization.
    let mut seed = 33u32;
    for rgba in pixels.bytes_mut().unwrap().chunks_exact_mut(4) {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        rgba.copy_from_slice(&(seed | 0xff000000).to_le_bytes());
    }
    pixels
        .encode(EncodedImageFormat::PNG, None)
        .unwrap()
        .to_vec()
}

fn download(client: &mut Client, mut args: Value, expected: &[u8]) {
    let mut bytes = Vec::new();
    loop {
        let response = client.call("get_asset", args.clone());
        assert_ne!(
            response["isError"], true,
            "{}",
            response["content"][0]["text"]
        );
        let part = &response["structuredContent"];
        for key in ["id", "design_id", "revision"] {
            assert_eq!(part[key], args[key]);
        }
        assert_eq!(part["mimeType"], "image/png");
        assert_eq!(part["encoding"], "base64");
        assert_eq!(part["total_bytes"], expected.len());
        assert_eq!(part["offset"], bytes.len());
        let chunk = STANDARD.decode(part["data"].as_str().unwrap()).unwrap();
        assert!((1..=1536 * 1024).contains(&chunk.len()));
        bytes.extend(chunk);
        assert!(bytes.len() <= expected.len());
        if part["next_offset"].is_null() {
            break;
        }
        assert_eq!(part["next_offset"], bytes.len());
        args["offset"] = part["next_offset"].clone();
    }
    assert!(bytes == expected);
}

#[test]
fn large_png_is_lossless_and_each_page_requires_an_authorized_reference() {
    let dir = std::env::temp_dir().join(format!("od-large-{}", Uuid::new_v4()));
    let mut host = Host::open(&dir).unwrap();
    change(&mut host, vec![], Action::Artboard);
    let conversation = host.snapshot().unwrap().current.id;
    host.handle(Command::Reference(
        conversation.clone(),
        Reference::Clipboard(photo()),
    ))
    .unwrap();
    let digest = host.snapshot().unwrap().attachments[0].digest.clone();
    let expected = std::fs::read(dir.join("assets").join(&digest)).unwrap();
    assert!(expected.len() >= 8 * 1024 * 1024);
    host.handle(Command::Mcp(true)).unwrap();
    let view = host.snapshot().unwrap();
    let mut client = Client::new(&view.grants[0].configuration().unwrap());
    let mut args = json!({"design_id":view.current.design,"revision":view.revision,"id":digest});
    change(&mut host, vec![], Action::Image(digest));
    let draft = args.clone();
    args["revision"] = json!(host.snapshot().unwrap().revision);
    download(&mut client, args.clone(), &expected);
    assert_eq!(client.call("get_asset", draft)["isError"], true);
    for offset in [
        json!(-1),
        json!(1.5),
        json!(expected.len()),
        json!(u64::MAX),
    ] {
        args["offset"] = offset;
        assert_eq!(client.call("get_asset", args.clone())["isError"], true);
    }
    args["offset"] = json!(expected.len() - 1);
    host.handle(Command::New { reuse: false }).unwrap();
    assert_eq!(client.call("get_asset", args.clone())["isError"], true);
    host.handle(Command::Switch(conversation)).unwrap();
    let tail = client.call("get_asset", args.clone());
    assert_eq!(
        tail["structuredContent"]["data"],
        STANDARD.encode(&expected[expected.len() - 1..])
    );
    host.handle(Command::Mcp(false)).unwrap();
    assert_eq!(client.call("get_asset", args)["isError"], true);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
