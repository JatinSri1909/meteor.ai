"""Run with Python and Playwright after building the release server."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from urllib.error import URLError
from urllib.request import Request, urlopen

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]


def wait_for_server(url):
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        try:
            with urlopen(url + "/api/projects", timeout=1):
                return
        except URLError:
            time.sleep(0.1)
    raise RuntimeError("Meteor did not start")


def api(url, path, payload=None, content="application/json"):
    if isinstance(payload, dict):
        payload = json.dumps(payload).encode()
    headers = {"Content-Type": content} if payload is not None else {}
    with urlopen(Request(url + path, data=payload, headers=headers), timeout=90) as response:
        return json.load(response)


def run_browser(url, browser):
    page = browser.new_page(viewport={"width": 1280, "height": 800})
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(url)
    expect(page.locator("#ws-status")).to_contain_text("Live")

    if not page.locator("#project-dialog").is_visible():
        page.locator("#project-menu").click()
        page.locator('[data-menu-action="new"]').click()
    page.locator("#project-name").fill("Editor Smoke")
    page.locator("[data-project=new]").click()
    expect(page.locator("#project-dialog")).not_to_be_visible()
    expect(page.locator("#header-project-name")).to_have_text("Editor Smoke")
    expect(page.locator("#project-menu")).to_contain_text("Project")
    expect(page.locator("#mode-object")).to_have_class("seg-btn active")
    expect(page.locator('a[href="/api/export.json"] svg')).to_be_visible()
    header_order = page.evaluate("""() => {
      const box = sel => document.querySelector(sel).getBoundingClientRect();
      return {
        brandLeft: box('.brand').left,
        projectLeft: box('#project-menu').left,
        nameLeft: box('#header-project-name').left,
        viewLeft: box('#view-mode').left,
        objectLeft: box('#mode-object').left,
      };
    }""")
    assert header_order["brandLeft"] < header_order["projectLeft"] < header_order["nameLeft"]
    assert header_order["viewLeft"] < header_order["objectLeft"]

    page.locator("#model-file").set_input_files({
        "name": "triangle.obj",
        "mimeType": "application/octet-stream",
        "buffer": b"o SmokeTriangle\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    })
    expect(page.locator("#hud-stats")).to_contain_text("1 triangles")
    page.evaluate("""
      async () => {
        const { transformControls, gizmoTarget } = await import('/features/viewport/engine.js');
        transformControls.dragging = true;
        gizmoTarget.position.x += 2;
        transformControls.dispatchEvent({ type: 'objectChange' });
      }
    """)
    page.wait_for_function("""
      async () => {
        const { sceneGroup } = await import('/features/viewport/engine.js');
        return sceneGroup.children.some(root => root.matrix.elements[12] > 1.9);
      }
    """)
    assert api(url, "/api/scene")["scene"]["objects"][0]["location"][0] == 0
    page.evaluate("""
      async () => {
        const { transformControls } = await import('/features/viewport/engine.js');
        transformControls.dragging = false;
      }
    """)
    page.wait_for_function("""
      async () => {
        const { appState } = await import('/shared/state.js');
        return appState.latestState.objects[0].location[0] > 1.9;
      }
    """)
    api(url, "/api/tool", {"name": "undo", "arguments": {}})
    assert api(url, "/api/scene")["scene"]["objects"][0]["location"][0] == 0
    for frame, value in ((1, [0, 0, 0]), (60, [2, 0, 0])):
        assert api(url, "/api/tool", {
            "name": "animation_ops",
            "arguments": {
                "operation": "insert_keyframe",
                "target": {"kind": "object_location", "object": "SmokeTriangle"},
                "frame": frame,
                "value": value,
            },
        })["ok"]
    page.locator("#view-mode").click()
    expect(page.locator("body")).to_have_class("model-view")
    expect(page.locator("#axis-gizmo")).not_to_be_visible()
    play = page.locator("#anim-play-btn")
    play.click()
    page.wait_for_function("""
      async () => {
        const { appState } = await import('/shared/state.js');
        return appState.latestState.animation.current_frame > 2;
      }
    """)
    play.click()
    page.keyboard.press("Escape")
    expect(page.locator("body")).not_to_have_class("model-view")

    page.locator("#project-menu").click()
    expect(page.locator("#project-dropdown")).to_be_visible()
    page.locator('[data-menu-action="save"]').click()
    expect(page.locator("#project-dropdown")).not_to_be_visible()
    project = api(url, "/api/projects")["data"]
    assert project["active"] == "Editor Smoke"
    thumbnail = project["metadata"][0]["thumbnail"]
    with urlopen(url + thumbnail) as response:
        assert response.headers["Content-Type"] == "image/webp"
        assert response.read(12)[8:12] == b"WEBP"
    page.locator("#project-menu").click()
    page.locator('[data-menu-action="browse"]').click()
    expect(page.locator(".project-card img")).to_be_visible()
    page.locator("[data-project=close]").click()
    assert not errors, errors
    page.close()


def main():
    options = argparse.ArgumentParser(description=__doc__)
    options.add_argument("--chrome", type=Path)
    args = options.parse_args()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]

    sandbox = ROOT / "target" / f"editor-smoke-{port}"
    env = {**os.environ, "METEOR_PROJECT_DIR": str(sandbox)}
    executable = ROOT / "target" / "release" / ("meteor.exe" if os.name == "nt" else "meteor")
    command = [str(executable), "serve", "--port", str(port)]
    url = f"http://127.0.0.1:{port}"
    with subprocess.Popen(command, cwd=ROOT, env=env) as server:
        try:
            wait_for_server(url)
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(
                    executable_path=str(args.chrome) if args.chrome else None,
                    args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
                )
                run_browser(url, browser)
                browser.close()
        finally:
            server.terminate()
    with subprocess.Popen(command, cwd=ROOT, env=env) as server:
        try:
            wait_for_server(url)
            assert api(url, "/api/projects", {"action": "open", "name": "Editor Smoke"})["ok"]
            assert api(url, "/api/scene")["scene"]["objects"][0]["name"] == "SmokeTriangle"
            with urlopen(url + "/api/export.glb") as response:
                model = response.read()
            imported = api(url, "/api/import?format=glb", model, "application/octet-stream")
            assert imported["ok"]
            assert len(api(url, "/api/scene")["scene"]["objects"]) == 2
        finally:
            server.terminate()
    print("Editor smoke test passed")


if __name__ == "__main__":
    main()
