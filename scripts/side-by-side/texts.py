#!/usr/bin/env python3
"""Lists the current client's texts that appear nowhere in this client.

usage: texts.py <OwnCord checkout>"""

import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
RUST_STRING = re.compile(r'"((?:[^"\\]|\\.)*)"')
ENTRY = re.compile(
    r'^\s*"?([\w.\-]+)"?:\s*\n?\s*(?:"((?:[^"\\]|\\.)*)"|\'((?:[^\'\\]|\\.)*)\'|`([^`]*)`)',
    re.MULTILINE,
)


def plain(text):
    """A text without its placeholders' names, punctuation and capitals."""
    text = re.sub(r"\{[^}]*\}", "{}", text)
    text = text.replace("…", "...").replace("’", "'").replace("—", "-").lower()
    return re.sub(r"[^a-z0-9{}]+", " ", text).strip()


def rust_texts():
    found = set()
    for folder in ("app", "crates"):
        for path in (REPO / folder).rglob("*.rs"):
            if "tests" not in path.parts:
                source = re.sub(r"\\\n\s*", "", path.read_text(encoding="utf-8"))
                found.update(plain(text) for text in RUST_STRING.findall(source))
    return found


def current_texts(catalogue):
    source = re.sub(r"//.*", "", catalogue.read_text(encoding="utf-8"))
    for key, *forms in ENTRY.findall(source):
        text = next((form for form in forms if form), "")
        if len(plain(text)) >= 3:
            yield key, text


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    folder = Path(sys.argv[1]) / "Client/src/i18n"
    catalogues = sorted(p for p in folder.glob("*.ts") if ".test" not in p.name)
    if not catalogues:
        raise SystemExit(f"no texts in {folder}")
    ours = rust_texts()
    total = absent = 0
    for catalogue in catalogues:
        entries = list(current_texts(catalogue))
        missing = [(key, text) for key, text in entries if plain(text) not in ours]
        total, absent = total + len(entries), absent + len(missing)
        print(f"## {catalogue.name}: {len(missing)}")
        for key, text in missing:
            print(f"   {key} | {text[:150]}")
    print(f"{absent} of {total} texts not found")


main()
