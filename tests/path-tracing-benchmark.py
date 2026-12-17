"""Measure end-to-end headless path tracing on the Meteor studio scene."""
import argparse
import json
import math
from pathlib import Path
import socket
import statistics
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", required=True, type=Path, help="Release Meteor built with --features gpu")
    parser.add_argument("--runs", type=int, default=10)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")

    binary = args.bin.resolve()
    root = Path(__file__).resolve().parents[1]
    studio = root / "examples" / "path_tracing.json"
    settings = dict(engine="path_tracer", view="camera", width=1920, height=1080,
                    samples=4, max_bounces=6, backend="gpu", denoise=True)
    with tempfile.TemporaryDirectory(prefix="meteor-preview-") as directory:
        directory = Path(directory)
        recipe = json.loads(studio.read_text(encoding="utf-8"))
        recipe[-1]["arguments"] = {**settings, "save_path": str(directory / "preview.png")}
        cold = directory / "recipe.json"
        cold.write_text(json.dumps(recipe), encoding="utf-8")
        start = time.perf_counter()
        subprocess.run([str(binary), "exec", str(cold), "--fast"], cwd=root,
                       stdout=subprocess.DEVNULL, check=True, timeout=120)
        print(json.dumps({"cold_cli_ms": 1000 * (time.perf_counter() - start)}), flush=True)

    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    server = subprocess.Popen([str(binary), "serve", "--port", str(port), "--load", str(studio)],
                              cwd=root, stdout=subprocess.PIPE)
    try:
        if b"listening" not in server.stdout.readline():
            raise RuntimeError("Meteor did not start")
        times = []
        for seed in range(args.runs + 1):
            request = Request(
                f"http://127.0.0.1:{port}/api/render.png",
                data=json.dumps({**settings, "seed": seed}).encode(),
                headers={"Content-Type": "application/json"},
            )
            start = time.perf_counter()
            with urlopen(request, timeout=120) as response:
                png = response.read()
                elapsed_ms = 1000 * (time.perf_counter() - start)
                if (response.headers.get("X-Meteor-Render-Backend") != "gpu"
                        or not png.startswith(b"\x89PNG\r\n\x1a\n")):
                    raise RuntimeError("Expected a hardware-rendered PNG")
                print(json.dumps({
                    "seed": seed,
                    "warmup": seed == 0,
                    "wall_ms": elapsed_ms,
                    "adapter": response.headers.get("X-Meteor-Render-Adapter"),
                    "server_timing": response.headers.get("Server-Timing"),
                }), flush=True)
            if seed:
                times.append(elapsed_ms)
        print(json.dumps({
            "median_ms": statistics.median(times),
            "p95_ms": sorted(times)[math.ceil(0.95 * len(times)) - 1],
        }))
    finally:
        server.terminate()
        server.wait(timeout=10)


if __name__ == "__main__":
    main()
