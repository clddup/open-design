"""Compare the standalone Folio implementation with an od-mcp test capture."""
import base64
import io
import json
import sys
from collections import Counter
from pathlib import Path

from PIL import Image, ImageChops, ImageStat
from playwright.sync_api import sync_playwright


def render(size, output):
    with sync_playwright() as driver:
        browser = driver.chromium.launch(channel="chrome")
        page = browser.new_page(viewport=dict(zip(("width", "height"), size)),
                                device_scale_factor=1, offline=True)
        page.goto(Path(__file__).with_name("index.html").resolve().as_uri())
        page.screenshot(path=output)
        boxes = page.locator("[data-node]").evaluate_all("""els => els.map(el => {
            const {x,y,width,height} = el.getBoundingClientRect();
            return [el.dataset.node, [x,y,width,height]];
        })""")
        texts = page.evaluate("""() => {
            const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
            const lines = [];
            while (walker.nextNode()) {
                const n = walker.currentNode;
                if (n.textContent.trim() && n.parentElement.checkVisibility())
                    lines.push(n.textContent.trim());
            }
            return lines;
        }""")
        paid = page.locator(".status:not(.pending)").evaluate_all("els => els.map(e => e.dataset.node)")
        rows = page.locator("tbody tr").count()
        columns = page.locator("thead th").count()
        browser.close()
    return dict(boxes), texts, paid, (rows, columns)


def bounds(nodes, key):
    node = nodes[key]
    x, y = node["x"], node["y"]
    parent = node["parent"]
    while parent:
        x += nodes[parent]["x"]
        y += nodes[parent]["y"]
        parent = nodes[parent]["parent"]
    return x, y, node["width"], node["height"]


def compare(capture, output):
    data = json.loads(capture.read_text(encoding="utf-8"))
    reference = Image.open(io.BytesIO(base64.b64decode(data["png"]))).convert("RGB")
    boxes, texts, paid, table = render(reference.size, output)
    nodes = {n["id"]: n for n in data["nodes"]}
    expected = Counter(n["content"]["text"] for n in nodes.values() if n["content"]["kind"] == "text")
    errors = {k: max(abs(a-b) for a, b in zip(box, bounds(nodes, k))) for k, box in boxes.items()}
    difference = ImageChops.difference(reference, Image.open(output).convert("RGB"))
    r, g, b = difference.split()
    histogram = ImageChops.lighter(ImageChops.lighter(r, g), b).histogram()
    print(json.dumps({
        "anchors": len(boxes), "max_error_px": max(errors.values()), "text_nodes": len(texts),
        "table": table, "paid": len(paid), "mean_rgb_error": sum(ImageStat.Stat(difference).mean) / 3,
        "fraction_over_16": sum(histogram[17:]) / sum(histogram),
    }, indent=2))
    assert len(boxes) == 26 and max(errors.values()) <= 1, errors
    assert expected == Counter(texts), (expected - Counter(texts), Counter(texts) - expected)
    assert sorted(paid) == sorted(item["id"] for item in data["components"])
    assert table == (4, 5)


if __name__ == "__main__":
    compare(Path(sys.argv[1]), Path(sys.argv[2]))
