#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname -- "$0")/.."
exec python3 - "$@" <<'PY'
import json
import os
import re
import subprocess
import sys
from pathlib import Path

# Named colors from https://www.w3.org/TR/css-color-4/#named-colors.
COLORS = frozenset("""
aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond
blue blueviolet brown burlywood cadetblue chartreuse chocolate coral
cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray
darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid
darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey
darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue
firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod
gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki
lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan
lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon
lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue
lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue
mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen
mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin
navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod
palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum
powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon
sandybrown seagreen seashell sienna silver skyblue slateblue slategray
slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet
wheat white whitesmoke yellow yellowgreen
""".split())
RULES = [
    (r"#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?)\s*\(", "literal color"),
    (r"\|\s*safe\b", "unsafe template filter"),
    (r"\b(?:fetch|XMLHttpRequest)\s*\((?!\s*(?:['\"](?:/store/|/_sf/)|form\.action\b))", "request must target /store/, /_sf/, or form.action"),
    (r"\b(?:src|href)\s*=\s*['\"]?\s*(?:https?:)?//", "external src or href"),
    (r"\binnerHTML\b", "innerHTML is prohibited"),
]
DECLARATION = re.compile(
    r"(?<![-\w])([a-z][\w-]*|--[\w-]+)\s*:\s*([^;{}\n]+)", re.I
)
TOKEN_VALUE = re.compile(r"var\(\s*--[\w-]+\s*\)", re.I)
TEXT_EXTENSIONS = (".css", ".js", ".mjs", ".html", ".j2", ".svg")


def scan_text(path, text, fail):
    for pattern, reason in RULES:
        for match in re.finditer(pattern, text, re.I):
            if reason == "external src or href" and not (
                path.name.lower().endswith((".html", ".j2", ".svg"))
            ):
                continue
            fail(path, text.count("\n", 0, match.start()) + 1, reason)
    for match in DECLARATION.finditer(text):
        property_name, value = match.groups()
        property_name = property_name.lower()
        value = value.strip().rstrip("'\"").strip()
        line = text.count("\n", 0, match.start()) + 1
        if property_name in ("font-family", "box-shadow", "border-radius"):
            zero_allowed = property_name != "font-family" and value == "0"
            if not zero_allowed and TOKEN_VALUE.fullmatch(value) is None:
                fail(path, line, f"{property_name} must use a token")
        if (
            path.suffix.lower() == ".css"
            or property_name.startswith("--")
            or property_name in ("color", "background", "background-color", "fill", "stroke",
                                 "border", "border-color", "box-shadow", "text-shadow")
        ):
            words = set(re.findall(r"(?<![-\w])[a-z][a-z-]*", value.lower()))
            if words & COLORS:
                fail(path, line, "named color")


def contrast(ink, canvas):
    # WCAG relative luminance in linear sRGB. Composite translucent ink on the canvas.
    def rgba(value):
        channels = [int(value[i:i + 2], 16) / 255 for i in range(1, len(value), 2)]
        return channels + [1] if len(channels) == 3 else channels

    def luminance(rgb):
        linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
        return sum(c * w for c, w in zip(linear, (0.2126, 0.7152, 0.0722)))

    foreground, background = rgba(ink), rgba(canvas)
    if background[3] != 1:
        return 0
    alpha = foreground[3]
    fg = luminance([a * alpha + b * (1 - alpha) for a, b in zip(foreground, background)])
    bg = luminance(background[:3])
    return (max(fg, bg) + 0.05) / (min(fg, bg) + 0.05)


def check(directory):
    failed = False

    def fail(path, line, reason):
        nonlocal failed
        failed = True
        print(f"FAIL: {directory.name}: {path.as_posix()}:{line}: {reason}", file=sys.stderr)

    manifest_path = directory / "theme.json"
    if directory.is_symlink() or manifest_path.is_symlink():
        fail(Path("theme.json"), 1, "theme paths must stay inside the theme folder")
        return False
    if not manifest_path.is_file():
        fail(Path("theme.json"), 1, "theme manifest is missing")
        return False
    result = subprocess.run(
        ["cargo", "run", "--locked", "-q", "-p", "stheno-storefront", "--no-default-features", "--bin",
         "validate-theme", "--", str(directory)],
        check=False,
    )
    if result.returncode:
        fail(Path("theme.json"), 1, "manifest validation failed")
        return False
    manifest_text = manifest_path.read_text(encoding="utf-8")
    manifest = json.loads(manifest_text)
    expected_id = directory.name.removeprefix("_")
    if manifest["id"] != expected_id:
        fail(Path("theme.json"), 1, "theme id must match the theme folder")
    defaults = {token["id"]: token["default"] for token in manifest["tokens"]
                if token["type"] == "color"}
    if not {"ink", "canvas"} <= defaults.keys() or contrast(defaults["ink"], defaults["canvas"]) < 4.5:
        fail(Path("theme.json"), 1, "ink/canvas contrast must be at least 4.5:1")
    for root, dirs, files in os.walk(directory, followlinks=False):
        for name in sorted(dirs + files):
            path = Path(root) / name
            relative = path.relative_to(directory)
            if path.is_symlink():
                fail(relative, 1, "theme paths must stay inside the theme folder")
            elif relative.parts[:2] == ("templates", "core"):
                fail(relative, 1, "core partials belong to the engine")
            elif path.is_file() and path.name.lower().endswith(TEXT_EXTENSIONS):
                try:
                    scan_text(relative, path.read_text(encoding="utf-8"), fail)
                except (OSError, UnicodeError):
                    fail(relative, 1, "theme source must be readable UTF-8")
    return not failed


directories = [Path(value) for value in sys.argv[1:]] or [
    path for path in sorted(Path("themes").iterdir()) if path.is_dir() or path.is_symlink()
]
results = [check(directory) for directory in directories]
sys.exit(0 if all(results) else 1)
PY
