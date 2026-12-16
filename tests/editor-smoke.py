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

    page.once("dialog", lambda dialog: dialog.accept("Editor Smoke"))
    page.locator("#project-menu").click()
    page.locator('[data-menu-action="new"]').click()
    expect(page.locator("#project-dropdown")).not_to_be_visible()
    expect(page.locator("#project-menu")).to_contain_text("Projects")
    expect(page.locator("#mode-object")).to_have_class("seg-btn active")
    page.locator("#export-menu-btn").click()
    expect(page.locator('#export-dropdown a[href="/api/export.json"] svg')).to_be_visible()
    page.locator("#export-menu-btn").click()
    header_order = page.evaluate("""() => {
      const box = sel => document.querySelector(sel).getBoundingClientRect();
      return {
        brandLeft: box('.brand').left,
        projectLeft: box('#project-menu').left,
        viewLeft: box('#view-mode').left,
        objectLeft: box('#mode-object').left,
      };
    }""")
    assert header_order["brandLeft"] < header_order["projectLeft"] < header_order["viewLeft"] < header_order["objectLeft"]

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
    expect(page.locator('[data-open-project="Editor Smoke"]')).to_be_visible()
    page.keyboard.press("Escape")
    assert not errors, errors
    page.close()


def run_groups_e2e(url, browser):
    page = browser.new_page(viewport={"width": 1280, "height": 800})
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(url)
    expect(page.locator("#ws-status")).to_contain_text("Live")

    page.once("dialog", lambda dialog: dialog.accept("Groups Smoke"))
    page.locator("#project-menu").click()
    page.locator('[data-menu-action="new"]').click()
    expect(page.locator("#outliner-list")).to_contain_text("No objects yet.")

    assert api(url, "/api/tool", {"name": "add_primitive", "arguments": {"name": "LeftBox", "type": "cube", "location": [-2, 0, 0]}})["ok"]
    assert api(url, "/api/tool", {"name": "add_primitive", "arguments": {"name": "RightBox", "type": "cube", "location": [2, 0, 0]}})["ok"]
    expect(page.locator('.outliner-item[data-object="LeftBox"]')).to_be_visible()
    expect(page.locator('.outliner-item[data-object="RightBox"]')).to_be_visible()

    # Sidebar must NOT have dedicated Group/Ungroup buttons
    expect(page.locator("#btn-group-objects")).to_have_count(0)
    expect(page.locator("#btn-ungroup-objects")).to_have_count(0)

    # Multi-select in outliner (click + Shift+click) and Group via right-click context menu
    page.locator('.outliner-item[data-object="LeftBox"] .outliner-left').click()
    page.locator('.outliner-item[data-object="RightBox"] .outliner-left').click(modifiers=["Shift"])
    page.locator('.outliner-item[data-object="RightBox"] .outliner-left').click(button="right")
    expect(page.locator(".outliner-context-menu")).to_be_visible()
    page.locator(".outliner-context-menu .menu-item", has_text="Group").first.click()
    expect(page.locator('.outliner-item[data-object="Group"].active')).to_be_visible()

    # Create OuterGroup around Group + SoloBox via Ctrl+G, then double-click rename in outliner
    assert api(url, "/api/tool", {"name": "add_primitive", "arguments": {"name": "SoloBox", "type": "cube", "location": [0, 4, 0]}})["ok"]
    expect(page.locator('.outliner-item[data-object="SoloBox"]')).to_be_visible()
    page.locator('.outliner-item[data-object="Group"] .outliner-left').click()
    page.locator('.outliner-item[data-object="SoloBox"] .outliner-left').click(modifiers=["Shift"])
    page.locator('.outliner-item[data-object="SoloBox"] .outliner-left').click(button="right")
    page.locator(".outliner-context-menu .menu-item", has_text="Group").first.click()
    expect(page.locator('.outliner-item[data-object="Group.001"].active')).to_be_visible()

    page.locator('.outliner-item[data-object="Group.001"] .outliner-left').dblclick()
    rename_inp = page.locator('.outliner-item[data-object="Group.001"] .outliner-rename-input')
    expect(rename_inp).to_be_visible()
    rename_inp.fill("OuterGroup")
    rename_inp.press("Enter")
    expect(page.locator('.outliner-item[data-object="OuterGroup"].active')).to_be_visible()

    # Clear selection & frame scene, then delay the first /api/tool select call by 450ms
    assert api(url, "/api/tool", {"name": "object_ops", "arguments": {"operation": "select", "action": "clear"}})["ok"]
    page.wait_for_function("""
      async () => {
        const { appState } = await import('/shared/state.js');
        return appState.latestState?.active_object === null;
      }
    """)
    coords = page.evaluate("""
      async () => {
        const { frameScene } = await import('/features/viewport/camera.js');
        const { getActiveCamera, renderer } = await import('/features/viewport/engine.js');
        const THREE = await import('three');
        frameScene(false);
        const cam = getActiveCamera();
        cam.updateMatrixWorld();
        const p = new THREE.Vector3(-2, 0, 0).project(cam);
        const r = renderer.domElement.getBoundingClientRect();
        return {
          x: r.left + (p.x * 0.5 + 0.5) * r.width,
          y: r.top + (0.5 - p.y * 0.5) * r.height,
        };
      }
    """)

    select_calls = []
    def handle_tool_route(route):
        req = route.request
        body = req.post_data or ""
        if '"operation":"select"' in body:
            select_calls.append(body)
            if len(select_calls) == 1:
                time.sleep(0.45)
        route.continue_()

    page.route("**/api/tool", handle_tool_route)
    page.mouse.dblclick(coords["x"], coords["y"])
    expect(page.locator('.outliner-item[data-object="Group"].active')).to_be_visible()
    page.unroute("**/api/tool")
    assert len(select_calls) == 2, f"expected 2 select calls for double-click drill-down, got {select_calls}"

    # Visibility toggle on OuterGroup marks children hidden-inherited
    page.locator('.outliner-item[data-object="OuterGroup"] .vis-btn').click()
    expect(page.locator('.outliner-item[data-object="LeftBox"]')).to_have_class(
        "outliner-item is-hidden-inherited"
    )
    page.locator('.outliner-item[data-object="OuterGroup"] .vis-btn').click()

    # Ungroup Group via right-click context menu -> LeftBox stays under OuterGroup
    page.locator('.outliner-item[data-object="Group"] .outliner-left').click()
    page.locator('.outliner-item[data-object="Group"] .outliner-left').click(button="right")
    page.locator(".outliner-context-menu .menu-item", has_text="Ungroup").click()
    expect(page.locator('.outliner-item[data-object="Group"]')).to_have_count(0)
    assert api(url, "/api/scene")["scene"]["objects"][1]["parent"] == "OuterGroup"

    # Keyboard shortcuts: Ctrl+F focuses search, Delete deletes selection, Ctrl+Z undoes, Ctrl+Y redoes
    page.keyboard.press("Control+f")
    expect(page.locator("#scene-filter")).to_be_focused()
    page.keyboard.press("Escape")
    page.locator('.outliner-item[data-object="SoloBox"] .outliner-left').click()
    expect(page.locator('.outliner-item[data-object="SoloBox"].active')).to_be_visible()
    page.keyboard.press("Delete")
    expect(page.locator('.outliner-item[data-object="SoloBox"]')).to_have_count(0)
    page.keyboard.press("Control+z")
    expect(page.locator('.outliner-item[data-object="SoloBox"]')).to_be_visible()
    page.keyboard.press("Control+y")
    expect(page.locator('.outliner-item[data-object="SoloBox"]')).to_have_count(0)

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
                run_groups_e2e(url, browser)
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
