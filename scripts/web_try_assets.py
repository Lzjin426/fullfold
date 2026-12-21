"""Derive /try/ from the checked-in public showcase, without opening any library.

Run python scripts/web_try_assets.py after refreshing the official /demo/ bundle.
Only card metadata, bounded previews and individually addressable readings are
shipped here. Full-size images stay in the pinned showcase.
"""
from pathlib import Path
import json
import re

from web_demo_showcase import (
    COLOR_CENTERS, PREFIX, color_near, encode_webp, load_en_translations, load_json,
)

SITE = Path(__file__).resolve().parents[1] / "website"
OUT = SITE / "try"
SOURCE = SITE / "demo"
MAX_BYTES = 9_500


def preview(src: Path, dest: Path) -> None:
    for edge in (420, 360, 300, 240):
        _, _, size = encode_webp(src, dest, edge, MAX_BYTES, (82, 74, 66, 58))
        if size <= MAX_BYTES:
            return
    raise SystemExit(f"Thumbnail exceeds budget: {dest.name}")


def main() -> None:
    manifest = load_json(SOURCE / PREFIX / "manifest.json")
    translations = load_en_translations()["tags"]
    colors = [[code, name, english] for (code, name), english in zip(
        COLOR_CENTERS, "Red Orange Yellow Green Cyan Blue Purple Pink Brown White Gray Black".split(),
        strict=True,
    )]
    tags = {}
    cards = []
    (OUT / "reading").mkdir(parents=True, exist_ok=True)
    for item in manifest["items"]:
        key = item["id"]
        if not re.fullmatch("cap_[A-Z0-9]+", key):
            raise ValueError(key)
        for tag in item["tags"]:
            tags[tag] = translations.get(tag, tag)
        card = {
            "id": key,
            "title": [item["title"], item["title_en"]],
            "author": [item["author"], item.get("author_en", item["author"])],
            "tags": item["tags"],
            "colors": [i for i, (code, _) in enumerate(COLOR_CENTERS)
                       if any(color_near(c, code) for c in item["palette"])],
        }
        preview(SOURCE / item["thumb"], OUT / "thumbs" / f"{key}.webp")
        if item["kind"] == "image":
            card.update(asset=item["asset"], width=item["width"], height=item["height"])
            assert (SOURCE / item["asset"]).is_file()
        else:
            card.update(minutes=item["reading_min"])
            body = [item["markdown"], item["markdown_en"]]
            (OUT / "reading" / f"{key}.json").write_text(
                json.dumps(body, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n"
            )
        cards.append(card)

    def compact(data):
        return json.dumps(data, ensure_ascii=False, separators=(",", ":"))

    index = OUT / "catalog.json"
    index.write_text(
        '{"colors":' + compact(colors) + ',\n"tags":' + compact(tags) +
        ',\n"cards":[\n' + ",\n".join(map(compact, cards)) + "\n]}\n",
        encoding="utf-8", newline="\n",
    )
    print(f"{len(cards)} cards, {index.stat().st_size} bytes of metadata")


if __name__ == "__main__":
    main()
