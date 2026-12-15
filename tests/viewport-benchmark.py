"""Measure Solstice loading and orbit in Chrome with verified hardware WebGL."""
import argparse
import json
from pathlib import Path
import socket
import statistics
import subprocess
import time

from playwright.sync_api import sync_playwright


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chrome", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--software", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    with socket.socket() as port_socket:
        port_socket.bind(("127.0.0.1", 0))
        port = port_socket.getsockname()[1]
    executable = root / "target" / "release" / "meteor.exe"
    start = time.perf_counter()
    server = subprocess.Popen(
        [str(executable), "serve", "--port", str(port), "--load", "examples/solstice.json"],
        cwd=root, stdout=subprocess.PIPE,
    )
    try:
        if b"listening" not in server.stdout.readline():
            raise RuntimeError("Meteor did not start")
        server_ready = time.perf_counter() - start
        metrics = []
        flags = ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] if args.software else [
            "--use-angle=d3d11", "--disable-software-rasterizer"
        ]
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=str(args.chrome), args=flags)
            for _ in range(args.runs):
                page = browser.new_page(viewport={"width": 1280, "height": 800})
                page.goto(f"http://127.0.0.1:{port}", wait_until="domcontentloaded")
                page.wait_for_function("performance.getEntriesByName('meteor-initial-scene').length > 0", timeout=90000)
                result = page.evaluate("""async () => {
                  const engine = await import('/features/viewport/engine.js');
                  const gl = engine.renderer.getContext();
                  const ext = gl.getExtension('WEBGL_debug_renderer_info');
                  const gpu = ext && gl.getParameter(ext.UNMASKED_RENDERER_WEBGL);
                  const camera = engine.getActiveCamera();
                  const controls = engine.controls;
                  const samples = [];
                  controls.dispatchEvent({ type: 'start' });
                  for (let i = 0; i < 100; i++) {
                    camera.position.sub(controls.target).applyAxisAngle(camera.up, 0.012).add(controls.target);
                    if (i === 50) camera.position.lerp(controls.target, 0.12);
                    controls.update();
                    engine.requestViewportRender();
                    samples.push(await new Promise(requestAnimationFrame));
                  }
                  const drawCalls = engine.renderer.info.render.calls;
                  const triangles = engine.renderer.info.render.triangles;
                  controls.dispatchEvent({ type: 'end' });
                  const intervals = samples.slice(11).map((stamp, i) => stamp - samples[i + 10]);
                  intervals.sort((a,b) => a - b);
                  const stages = Object.fromEntries(performance.getEntriesByType('measure')
                    .filter(entry => entry.name.startsWith('meteor-')).map(entry => [entry.name, entry.duration]));
                  return { gpu, preparationMs: stages['meteor-initial-scene'], stages,
                    orbitFps: 1000 * intervals.length / intervals.reduce((a,b) => a+b,0),
                    p95FrameMs: intervals[Math.floor(intervals.length * 0.95)], drawCalls, triangles,
                    heapBytes: performance.memory?.usedJSHeapSize || null };
                }""")
                if not args.software and (not result["gpu"] or "swiftshader" in result["gpu"].lower()):
                    raise RuntimeError(f"Hardware WebGL unavailable: {result['gpu']}")
                metrics.append(result)
                print(json.dumps(result), flush=True)
                page.close()
            browser.close()
        keys = ["preparationMs", "orbitFps", "p95FrameMs", "drawCalls", "triangles"]
        median = {key: statistics.median(run[key] for run in metrics) for key in keys}
        stage_names = set.intersection(*(set(run["stages"]) for run in metrics))
        stages = {name: statistics.median(run["stages"][name] for run in metrics)
                  for name in sorted(stage_names)}
        print(json.dumps({"renderer": metrics[0]["gpu"], "serverReadySeconds": server_ready,
                          "median": median, "medianStagesMs": stages}))
    finally:
        server.terminate()
        server.wait()


if __name__ == "__main__":
    main()
