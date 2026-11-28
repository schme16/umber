#!/usr/bin/env python3
"""Where things are on a screenshot of Umber, for scripts/capture.sh's click_text and rail helpers,
so a capture script finds a button by its name instead of by pixels that move whenever a panel
does.

  capture_find.py text IMAGE "Got it" [N]     middle of the Nth (default 1st) place those words sit, "x y"
  capture_find.py rail  TOOL|colour|swap      middle of that button on the tool rail, "x y"

Text is read with tesseract, so it finds what is written on a button or a card; an icon has no
words, which is what `rail` is for. The rail's order is read from Tool::ALL in src/app.rs, so a
new tool moves the buttons below it here too. Exit status 1 when it isn't found.
"""
import csv
import io
import re
import subprocess
import sys
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent / "src" / "app.rs"
# The rail's first button, and the room between buttons, in a window tall enough for one column
# (about 800 px; a short screen puts the tools two across, which this doesn't follow).
RAIL_X, RAIL_Y0, RAIL_STEP = 47, 98, 48
# From the last tool to the colour dots, and on to the swap button.
RAIL_TO_COLOUR, RAIL_TO_SWAP = 58, 101


def words(image, scale=2):
    """Every word tesseract reads: (line key, text, left, top, width, height) in the image's pixels.
    The picture is read at twice the size, in grey, which is what makes small light-on-brass
    labels come out."""
    big = Path(str(image) + ".x2.png")
    subprocess.run(["convert", str(image), "-resize", f"{scale * 100}%", "-colorspace", "Gray", str(big)], check=False)
    out = subprocess.run(
        ["tesseract", str(big), "stdout", "--psm", "11", "tsv"],
        capture_output=True, text=True, check=False,
    ).stdout
    big.unlink(missing_ok=True)
    rows = csv.DictReader(io.StringIO(out), delimiter="\t", quoting=csv.QUOTE_NONE)
    found = []
    for r in rows:
        text = (r.get("text") or "").strip()
        if r.get("level") != "5" or not text:
            continue
        key = (r["block_num"], r["par_num"], r["line_num"])
        found.append((key, text, *(int(r[k]) // scale for k in ("left", "top", "width", "height"))))
    return found


def norm(s):
    return re.sub(r"[^a-z0-9]", "", s.lower())


def find_text(image, phrase, nth=1):
    want = [norm(w) for w in phrase.split() if norm(w)]
    if not want:
        return None
    ws = words(image)
    hits = []
    # The words on their own, or one word where the reader ran two together ("Gotit").
    for size, match in ((len(want), lambda run: all(norm(r[1]) == w for r, w in zip(run, want))), (1, lambda run: norm(run[0][1]) == "".join(want))):
        for i in range(len(ws) - size + 1):
            run = ws[i : i + size]
            if all(r[0] == run[0][0] for r in run) and match(run):
                x0, y0 = min(r[2] for r in run), min(r[3] for r in run)
                x1, y1 = max(r[2] + r[4] for r in run), max(r[3] + r[5] for r in run)
                hits.append(((x0 + x1) // 2, (y0 + y1) // 2))
    hits.sort(key=lambda p: (p[1], p[0]))
    return hits[nth - 1] if len(hits) >= nth else None


def tools():
    text = SRC.read_text()
    block = re.search(r"const ALL: \[Tool; \d+\] =\s*\[(.*?)\];", text, re.S)
    return re.findall(r"Tool::(\w+)", block.group(1)) if block else []


def rail(which):
    names = tools()
    if not names:
        return None
    last = RAIL_Y0 + RAIL_STEP * (len(names) - 1)
    if which == "colour":
        return RAIL_X - 6, last + RAIL_TO_COLOUR
    if which == "swap":
        return RAIL_X, last + RAIL_TO_SWAP
    if which in names:
        return RAIL_X, RAIL_Y0 + RAIL_STEP * names.index(which)
    return None


def main(argv):
    if len(argv) >= 3 and argv[1] == "text":
        at = find_text(argv[2], argv[3], int(argv[4]) if len(argv) > 4 else 1)
    elif len(argv) == 3 and argv[1] == "rail":
        at = rail(argv[2])
    else:
        print(__doc__, file=sys.stderr)
        return 2
    if not at:
        return 1
    print(*at)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
