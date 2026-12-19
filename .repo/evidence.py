import base64
import io
import json
import math
import os
import re
import select
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SAMPLES = 11
SAMPLE_TIMEOUT = 60
TIMER = "/usr/bin/time"
HARNESS = (
    ".repo/evidence.py",
    ".repo/scenario.py",
    ".repo/scenes/",
    ".github/workflows/evidence.yml",
)


def run(*cmd, cwd=None, timeout=600):
    subprocess.run(cmd, check=True, cwd=cwd, timeout=timeout)


def node_version():
    import tomllib

    for path in (Path(".mise.toml"), Path("mise.toml")):
        if path.is_file():
            tools = tomllib.loads(path.read_text(encoding="utf-8")).get("tools", {})
            version = tools.get("node", "22")
            if isinstance(version, dict):
                version = version.get("version")
            if not isinstance(version, str) or not re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", version):
                raise ValueError(f"Expected a numeric Node pin in {path}")
            return version
    return "22"


def changes(base, head):
    names = subprocess.check_output(
        ["git", "diff", "--no-renames", "--name-only", "-z", base, head, "--"]
    )
    return [os.fsdecode(name) for name in names.split(b"\0") if name]


def snapshot(rev, root):
    root.mkdir()
    with tempfile.TemporaryFile() as f:
        subprocess.run(["git", "archive", "--format=tar", rev], stdout=f, check=True)
        f.seek(0)
        subprocess.run(["tar", "-xf", "-", "-C", root], stdin=f, check=True)


def measure(root, cmd):
    with tempfile.NamedTemporaryFile() as output:
        start = time.perf_counter_ns()
        with subprocess.Popen(
            [TIMER, "-f", "%M", "-o", output.name, *cmd],
            cwd=root,
            stdout=subprocess.DEVNULL,
            start_new_session=True,
        ) as process:
            try:
                with os.fdopen(os.pidfd_open(process.pid), "rb", buffering=0) as pid:
                    if not select.select([pid], [], [], SAMPLE_TIMEOUT)[0]:
                        raise subprocess.TimeoutExpired(cmd, SAMPLE_TIMEOUT)
            finally:
                os.killpg(process.pid, signal.SIGKILL)
            if process.wait():
                raise subprocess.CalledProcessError(process.returncode, cmd)
        return (time.perf_counter_ns() - start) / 1e6, int(output.read()) / 1024


def metrics(values):
    times, memory = zip(*values)
    return [
        round(x, 3)
        for x in (
            statistics.median(times),
            sorted(times)[math.ceil(0.95 * len(times)) - 1],
            max(memory),
        )
    ]


def visual(before, after):
    from PIL import Image, ImageChops

    def load(path):
        with Image.open(path, formats=["PNG"]) as image:
            if image.width * image.height > 4_000_000:
                raise ValueError("Oversized scene")
            return image.convert("RGB")

    a, b = load(before), load(after)
    if any(im.getcolors(8) is not None for im in (a, b)):
        raise ValueError("Blank scene")
    if a.size != b.size:
        raise ValueError("Use identical viewports")
    channels = ImageChops.difference(a, b).split()
    mask = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2])
    changed = a.width * a.height - mask.histogram()[0]
    diff = Image.new("RGB", a.size, "#181c25")
    diff.paste("#ff7055", mask=mask.point(lambda n: 255 if n else 0))

    def encode(image):
        image.thumbnail((800, 640))
        buf = io.BytesIO()
        image.quantize(128).save(buf, "PNG", optimize=True)
        return base64.b64encode(buf.getvalue()).decode("ascii")

    return dict(
        pixels=a.width * a.height,
        changed=changed,
        images=list(map(encode, (a, b, diff))),
    )


def compare(scenario, base, head, temp):
    roots = [temp / "base", temp / "head"]
    for rev, root in zip((base, head), roots):
        snapshot(rev, root)
    commands = [scenario.prepare(root) for root in roots]
    result = dict(
        version=1, base=base, head=head, workload=scenario.WORKLOAD, samples=SAMPLES
    )
    if scenario.SCENE:
        shots = [scenario.capture(root) for root in roots]
        result["scene"] = scenario.SCENE
        result.update(visual(*shots))
    samples = [[], []]
    for i in range(SAMPLES + 1):
        for j in (i % 2, 1 - i % 2):
            sample = measure(roots[j], commands[j])
            if i:
                samples[j].append(sample)
    result["metrics"] = list(map(metrics, samples))
    return result


class RustTest:
    NODE = True
    SCENE = None

    def __init__(self, paths, binary, test, title):
        self.PATHS, self.binary, self.test, self.WORKLOAD = paths, binary, test, title

    def install(self):
        pass

    def prepare(self, root):
        if (root / "web/package.json").is_file():
            node_install(root / "web")
        output = subprocess.check_output(
            [
                "cargo",
                "test",
                "--locked",
                "--bin",
                self.binary,
                "--no-run",
                "--message-format=json",
            ],
            cwd=root,
            text=True,
        )
        (exe,) = [
            item["executable"]
            for item in map(json.loads, output.splitlines())
            if item.get("executable") and item["target"]["name"] == self.binary
        ]
        cases = subprocess.check_output(
            [exe, "--list", "--format=terse"], cwd=root, text=True
        )
        (name,) = [
            line.removesuffix(": test")
            for line in cases.splitlines()
            if line.endswith("::" + self.test + ": test")
        ]
        return [exe, "--exact", name]


def main():
    if not Path(".repo/scenario.py").exists():
        print("run=no")
        return
    import scenario

    base, head = os.environ["BASE"], os.environ["HEAD"]
    bases = subprocess.check_output(
        ["git", "merge-base", "--all", "--", base, head], text=True
    ).splitlines()
    if len(bases) != 1:
        raise SystemExit("Comparison requires one merge base")
    start = bases[0]
    files = changes(start, head)
    if (
        hasattr(scenario, "RUST")
        and any(f.startswith(scenario.RUST[0]) for f in files)
        and not any(f.startswith(scenario.PATHS) for f in files)
    ):
        scenario = RustTest(*scenario.RUST)
    if sys.argv[1] == "scope":
        if any(f.startswith(HARNESS + scenario.PATHS) for f in files):
            print("run=yes")
            if scenario.NODE:
                print("node_version=" + node_version())
        return
    if sys.argv[1] != "compare":
        raise SystemExit("Expected scope or compare")
    if os.getenv("GITHUB_ACTIONS") == "true":
        if not Path(TIMER).exists():
            run("sudo", "apt-get", "update", "-qq")
            run("sudo", "apt-get", "install", "-y", "time")
        if scenario.SCENE:
            run(sys.executable, "-m", "pip", "install", "Pillow==12.2.0")
        scenario.install()
    with tempfile.TemporaryDirectory() as work:
        result = compare(scenario, start, head, Path(work))
    result.update(base=base, measured_base=start)
    if start != base:
        result["workload"] = f"Measured from {start[:12]}. " + result["workload"]
    Path("comparison.json").write_text(json.dumps(result))
    print(result["workload"], "median ms, p95 ms, peak MiB", result["metrics"])
    if "GITHUB_STEP_SUMMARY" in os.environ:
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            print("Advisory measurements (median ms, p95 ms, peak MiB)", file=summary)
            for rev, row in zip((start, head), result["metrics"]):
                print(f"\n- `{rev[:12]}` {row}", file=summary)
            if "changed" in result:
                print(
                    f"\n{result['changed']} of {result['pixels']} pixels differ.",
                    file=summary,
                )


def node_install(root):
    manager = json.loads((root / "package.json").read_text())["packageManager"].split(
        "+"
    )[0]
    run("npx", "--yes", manager, "install", "--frozen-lockfile", cwd=root)


def install_qt():
    run("sudo", "apt-get", "update", "-qq")
    run(
        "sudo",
        "apt-get",
        "install",
        "-y",
        "qml-qt6",
        "^qml6-module-qtqml",
        "^qml6-module-qtquick",
    )


def qml_scene(root, scene, gl=False):
    import shutil

    qml = shutil.which("qml6") or "/usr/lib/qt6/bin/qml"
    shutil.copyfile(scene, root / "Scene.qml")
    platform = (
        ["xvfb-run", "-a", "env", "QT_QPA_PLATFORM=xcb", "LIBGL_ALWAYS_SOFTWARE=1"]
        if gl
        else ["env", "QT_QPA_PLATFORM=offscreen", "QT_QUICK_BACKEND=software"]
    )
    run(
        *platform,
        "QML_XHR_ALLOW_FILE_READ=1",
        "QT_FORCE_STDERR_LOGGING=1",
        "TZ=UTC",
        qml,
        "-I",
        "tests/qml/stubs",
        "Scene.qml",
        cwd=root,
        timeout=30,
    )
    return root / "scene.png"


def rust_example(root, source):
    import shutil

    (root / "examples").mkdir(exist_ok=True)
    shutil.copyfile(source, root / "examples/measurement.rs")
    run("cargo", "build", "--locked", "--release", "--example", "measurement", cwd=root)
    return ["./target/release/examples/measurement"]


if __name__ == "__main__":
    main()
