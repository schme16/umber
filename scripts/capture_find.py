#!/usr/bin/env python3
"""Where things are on screen in Umber, for scripts/capture.sh's click_text, so a capture script finds a
button by its name instead of by pixels that move whenever a panel does.

  capture_find.py name  WIDGETS.json "Got it" [N] [x0,y0,x1,y1]
        middle of the Nth (default 1st) widget called that, "x y"; the box, if given, keeps to what
        sits inside it (the tool rail is "0,0,90,100000")
  capture_find.py at    WIDGETS.json X Y      what is under that pixel (for finding names to click)
  capture_find.py text  IMAGE "Got it" [N]    the same read off a screenshot with tesseract, for
                                              something with no name in the JSON

WIDGETS.json is what Umber writes when it runs with UMBER_WIDGETS=<file> (src/widget_names.rs): every
widget with words, as name, about (the whole tooltip), role and its box in screen pixels. A name is
the label, or the first line of an icon button's tooltip. It matches whole, or with a trailing
"(shortcut)" taken off, so "Brush" finds "Brush (B)"; a whole match beats one that only starts
with the words, which beats one that only has them somewhere inside; a button or a tool beats a plain
label of the same words. Exit status 1 when not found.
"""
import csv
import io
import json
import re
import subprocess
import sys
from pathlib import Path


def norm(s):
    return re.sub(r"[^a-z0-9]", "", s.lower())


def load(path):
    try:
        return json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return []


def centre(w):
    return (int(w["x0"] + w["x1"]) // 2, int(w["y0"] + w["y1"]) // 2)


def find_name(widgets, phrase, nth=1, box=None):
    want = norm(phrase)
    if not want:
        return None
    ranked = []
    for w in widgets:
        # Each piece of text also comes back as a "TextRun" inside its "Label", the same words twice, so
        # only the Label counts.
        if w["role"] == "TextRun":
            continue
        if box and not (box[0] <= w["x0"] and box[1] <= w["y0"] and w["x1"] <= box[2] and w["y1"] <= box[3]):
            continue
        full = norm(w["name"])
        bare = norm(re.sub(r"\s*\([^)]*\)\s*$", "", w["name"]))
        if want in (full, bare):
            rank = 0
        elif full.startswith(want):
            rank = 1
        elif want in full:
            rank = 2
        else:
            continue
        ranked.append((rank, w["role"] == "Label", w["y0"], w["x0"], w))
    if not ranked:
        return None
    # The best kind of match found, top to bottom and left to right within it.
    kind = min((r[1], r[0]) for r in ranked)
    best = sorted((r for r in ranked if (r[1], r[0]) == kind), key=lambda r: (r[2], r[3]))
    return centre(best[nth - 1][4]) if len(best) >= nth else None


def at(widgets, x, y):
    """The smallest widget with a name that has the pixel inside it, as "name | role | click_text ...",
    the last being the call that finds that same widget again."""
    over = [w for w in widgets if w["role"] != "TextRun" and w["x0"] <= x <= w["x1"] and w["y0"] <= y <= w["y1"]]
    over.sort(key=lambda w: (w["role"] == "Label", (w["x1"] - w["x0"]) * (w["y1"] - w["y0"])))
    if not over:
        # Nothing under it: the model or the canvas, or a name this lists differently. Say what is close.
        near = sorted((abs(centre(w)[0] - x) + abs(centre(w)[1] - y), w["name"][:30]) for w in widgets if w["role"] not in ("TextRun", "Label"))
        return "(nothing; near: " + ", ".join(f"{n} {d}" for d, n in near[:5] if d < 160) + ")"
    w = over[0]
    bare = re.sub(r"\s*\([^)]*\)\s*$", "", w["name"])
    for phrase in (bare, w["name"]):
        for n in range(1, 8):
            if find_name(widgets, phrase, n) == centre(w):
                return f"{w['name']} | {w['role']} | click_text \"{phrase}\"" + (f" {n}" if n > 1 else "")
    return f"{w['name']} | {w['role']} | ?"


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


def main(argv):
    if len(argv) >= 4 and argv[1] == "name":
        nth = int(argv[4]) if len(argv) > 4 and argv[4].isdigit() else 1
        box = next(([int(v) for v in a.split(",")] for a in argv[4:] if a.count(",") == 3), None)
        found = find_name(load(argv[2]), argv[3], nth, box)
    elif len(argv) == 5 and argv[1] == "at":
        found = at(load(argv[2]), int(argv[3]), int(argv[4]))
        if found:
            print(found)
            return 0
        return 1
    elif len(argv) >= 4 and argv[1] == "text":
        found = find_text(argv[2], argv[3], int(argv[4]) if len(argv) > 4 else 1)
    else:
        print(__doc__, file=sys.stderr)
        return 2
    if not found:
        return 1
    print(*found)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
