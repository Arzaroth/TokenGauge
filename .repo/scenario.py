from pathlib import Path
from evidence import node_install, run

PATHS = (
    "gnome/",
    "tests/gnome/",
    "tests/qml/fixtures/",
    "package.json",
    "pnpm-lock.yaml",
    "scripts/build.sh",
    "tsconfig.",
)
NODE = True
SCENE = "GNOME popup with the recorded panel"
WORKLOAD = "GNOME extension panel tests including Node startup"


def install():
    pass


def prepare(root):
    node_install(root)
    run("bash", "scripts/build.sh", cwd=root)
    return ["bash", "tests/gnome/run.sh"]


def capture(root):
    fixture = Path("tests/qml/fixtures/panel.json").resolve()
    run(
        "bash",
        "tests/gnome/shell/run.sh",
        "--monitor",
        "1280x900",
        "--json",
        fixture,
        "--out",
        root / "shell",
        cwd=root,
    )
    return root / "shell/top.png"


RUST = (
    ("crates/", "Cargo.", "rust-toolchain.toml"),
    "tokengauge-tui",
    "a_wrapped_title_and_note_keep_every_line_in_a_narrow_pane",
    "TUI narrow pane rendering test including test process startup",
)
