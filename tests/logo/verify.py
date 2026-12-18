"""Offline comparison of a logo SVG and its geometry control with native PNGs."""
import base64
import io
import sys
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree

from PIL import Image, ImageChops
from playwright.sync_api import sync_playwright


def render(page, source, size):
    # Load as an image only: never navigate to the SVG or inject it as markup.
    result = page.evaluate("""async ([svg, w, h]) => {
        const image = new Image();
        image.src = "data:image/svg+xml;base64," + svg;
        await image.decode();
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        canvas.getContext("2d").drawImage(image, 0, 0, w, h);
        return canvas.toDataURL().split(",")[1];
    }""", [source, *size])
    return Image.open(io.BytesIO(base64.b64decode(result))).convert("RGBa")


def contribution(original, control):
    # Compare premultiplied channels, including alpha on transparent backgrounds.
    bands = ImageChops.difference(original, control).split()
    delta = bands[0]
    for band in bands[1:]:
        delta = ImageChops.lighter(delta, band)
    return delta.point(lambda x: 255 if x > 16 else 0)


def pixels(mask):
    return mask.histogram()[255]


def paths(svg):
    nodes = ElementTree.fromstring(svg).iter("{http://www.w3.org/2000/svg}path")
    return Counter(p.get("d") for p in nodes if p.get("d"))


def compare(page, svg):
    original, control = svg.read_bytes(), svg.with_suffix(".control.svg").read_bytes()
    if not paths(original) - paths(control):
        raise ValueError("No additional SVG path geometry beyond the control")
    sources = [base64.b64encode(data).decode("ascii") for data in (original, control)]
    native = [Image.open(svg.with_suffix(s)).convert("RGBa")
              for s in (".png", ".control.png")]
    width, height = native[0].size
    for edge in (32, 64, 128, min(1024, max(width, height))):
        scale = edge / max(width, height)
        size = max(1, round(width * scale)), max(1, round(height * scale))
        actual = contribution(*(render(page, source, size) for source in sources))
        print(f"{size}: {pixels(actual)} changed SVG pixels")
        if not pixels(actual):
            raise ValueError(f"No visible path contribution at {size}")
    expected = contribution(*(img.resize(size, Image.Resampling.LANCZOS) for img in native))
    overlap = pixels(ImageChops.darker(actual, expected)) / pixels(ImageChops.lighter(actual, expected))
    print(f"Native/SVG path mask IoU: {overlap:.3f}")
    if overlap < 0.9:
        raise ValueError("Rendered SVG path contribution differs from native PNG")


if __name__ == "__main__":
    with sync_playwright() as driver:
        browser = driver.chromium.launch(channel="chrome")
        page = browser.new_page(offline=True)
        page.route("**/*", lambda route: route.abort())
        compare(page, Path(sys.argv[1]))
        browser.close()
