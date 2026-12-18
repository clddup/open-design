"""macOS Launch Services smoke: run with a local test DMG, never an installed workspace."""
import contextlib
import os
from pathlib import Path
import plistlib
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid


def run(*args):
    return subprocess.check_output(args, text=True, timeout=30).strip()


def prepare(root, image):
    mount = root / "mount"
    mount.mkdir()
    app = root / "OpenDesignTest.app"
    run("hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, image)
    try:
        run("ditto", mount / "OpenDesign.app", app)
    finally:
        run("hdiutil", "detach", mount)
    run("codesign", "--verify", "--deep", "--strict", app)
    plist = app / "Contents/Info.plist"
    metadata = plistlib.loads(plist.read_bytes())
    doc, = metadata["CFBundleDocumentTypes"]
    uti, = metadata["UTExportedTypeDeclarations"]
    assert doc["LSItemContentTypes"] == [uti["UTTypeIdentifier"]]
    assert uti["UTTypeTagSpecification"]["public.filename-extension"] == ["opendesign"]
    # Give only this disposable copy a separate Launch Services identity and workspace.
    metadata["CFBundleIdentifier"] = f"dev.opendesign.test.{uuid.uuid4().hex}"
    metadata["LSEnvironment"] = {"OD_WORKSPACE": str(root / "workspace")}
    doc["LSHandlerRank"] = "Alternate"
    plist.write_bytes(plistlib.dumps(metadata))
    run("codesign", "--force", "--sign", "-", app)
    return app


def state(db):
    with contextlib.closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as conn:
        return conn.execute("SELECT title,revision FROM conversations JOIN designs "
                            "ON conversations.design=designs.id ORDER BY active_order DESC").fetchall()


def wait_for(db, expected):
    deadline = time.monotonic() + 12
    rows = []
    while time.monotonic() < deadline:
        if db.exists():
            try:
                rows = state(db)
            except sqlite3.OperationalError:
                pass  # The schema transaction may still be open on cold launch.
            if rows == expected:
                return
        time.sleep(.1)
    raise AssertionError(f"expected {expected}, received {rows}")


def processes(app):
    exe = app / "Contents/MacOS/od-desktop"
    result = subprocess.run(["lsof", "-t", "-a", "-d", "txt", "-c", "od-desktop", exe],
                            text=True, capture_output=True, timeout=10)
    if result.returncode not in (0, 1):
        raise RuntimeError(result.stderr)
    return set(map(int, result.stdout.split()))


def verify(root, app):
    db = root / "workspace/workspace.sqlite"
    fixture = Path(__file__).resolve().parents[1] / "fixtures"
    cold = root / "初稿 #1.opendesign"
    warm = root / "Review 2.opendesign"
    broken = root / "broken.opendesign"
    shutil.copyfile(fixture / "folio.json", cold)
    shutil.copyfile(fixture / "reusable.json", warm)
    broken.write_text("not a package")
    launch = ["open", "-g", "-a", app]
    run(*launch, "-n", "--env", f"OD_WORKSPACE={db.parent}", "--stderr", root / "stderr.log", cold)
    expected = [(cold.stem, 1), ("新会话", 0)]
    wait_for(db, expected)
    original = processes(app)
    assert len(original) == 1, original
    print("cold: OK", flush=True)
    run(*launch, broken)
    run(*launch, warm)
    wait_for(db, [(warm.stem, 1)] + expected)
    assert processes(app) == original
    assert cold.read_bytes() == (fixture / "folio.json").read_bytes()
    assert warm.read_bytes() == (fixture / "reusable.json").read_bytes()
    assert broken.read_text() == "not a package"
    print("warm, invalid package, original files unchanged: OK")


def main(image):
    if sys.platform != "darwin":
        raise SystemExit("macOS required")
    with tempfile.TemporaryDirectory(prefix="od-finder-") as tmp:
        root = Path(tmp).resolve()
        app = prepare(root, image)
        try:
            verify(root, app)
        except Exception:
            log = root / "stderr.log"
            if log.exists():
                print(log.read_text()[-1000:], file=sys.stderr)
            raise
        finally:
            for pid in processes(app):
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
