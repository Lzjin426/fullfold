#!/usr/bin/env python3
"""准备网页演示包里的静态资源（图标子集、字体、演示图片与列表缩略图）。

图标按前端源码里实际用到的 `IconName` 从 gpui-kit-assets 注册表里挑出来复制，
这样升级 gpui-kit 后重跑一次打包脚本即可同步，不需要人工维护清单。

内置 24 图回退样本同样在构建期生成 <=720px 的 WebP 列表缩略图（适配 2x Retina）：
列表卡片只解码轻量缩略图，快看/详情仍读原图，避免 1150px 原图在 64 MB
缓存预算里反复淘汰、重解码造成快滚抖动。
"""

import io
import pathlib
import re
import shutil
import sys

# 官网其他区域仍在引用的 8 张原有示范素材（文章封面/插图也继续用它们）。
LEGACY_DEMO_IMAGES = [
    "gallery_botanical.jpg",
    "cover_ocean_glass.jpg",
    "gallery_vertical_arch.jpg",
    "gallery_pixel_lighthouse.jpg",
    "cover_typography_grid.jpg",
    "cover_architecture.jpg",
    "gallery_amber_dune.png",
    "gallery_neon_grid.png",
]

# 列表缩略图长边与体积上限：与 `scripts/web_demo_showcase.py` 的外置素材库一致。
THUMB_MAX_EDGE = 720
THUMB_MAX_BYTES = 120 * 1024
THUMB_QUALITIES = (88, 84, 80, 76)


def variant(stem: str) -> str:
    # 与 gpui-kit-assets/build.rs 的命名规则保持一致。
    return "".join(part[:1].upper() + part[1:].lower() for part in re.split(r"[-_.]", stem) if part)


def locked_assets_version(repo: pathlib.Path) -> str | None:
    """从 Cargo.lock 读取 gpui-kit-assets 的锁定版本，避免脚本写死版本号。"""
    lock = repo / "Cargo.lock"
    if not lock.is_file():
        return None
    match = re.search(
        r'\[\[package\]\]\s+name = "gpui-kit-assets"\s+version = "([^"]+)"',
        lock.read_text(encoding="utf-8"),
    )
    return match.group(1) if match else None


def find_assets_crate(repo: pathlib.Path) -> pathlib.Path:
    registry = pathlib.Path.home() / ".cargo" / "registry" / "src"
    version = locked_assets_version(repo)
    if version:
        candidates = sorted(registry.glob(f"*/gpui-kit-assets-{version}"))
        if candidates:
            return candidates[0]
    candidates = sorted(registry.glob("*/gpui-kit-assets-*"))
    if not candidates:
        label = version or "（版本见 Cargo.lock）"
        sys.exit(f"找不到 gpui-kit-assets {label} 源码目录（先 cargo fetch 一次）")
    return candidates[-1]


def copy_icons(repo: pathlib.Path, out: pathlib.Path) -> int:
    ga = find_assets_crate(repo)
    icons_dir = ga / "assets" / "icons"
    mapping = {variant(f.stem): f for f in icons_dir.glob("*.svg")}
    used = set()
    for f in (repo / "crates" / "app" / "src").rglob("*.rs"):
        for m in re.finditer(r"IconName::(\w+)", f.read_text(encoding="utf-8")):
            used.add(m.group(1))
    missing = sorted(v for v in used if v not in mapping)
    if missing:
        sys.exit(f"图标名未在 gpui-kit-assets 中注册：{missing}")
    defaults = [
        line.strip().split("/", 1)[-1]
        for line in (ga / "default-icons.txt").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    dest = out / "assets" / "icons"
    dest.mkdir(parents=True, exist_ok=True)
    files = {mapping[v] for v in used} | {icons_dir / d for d in defaults if (icons_dir / d).is_file()}
    print(f"icons: {len(used)} used, {len(defaults)} defaults, {len(files)} total")
    for f in sorted(files):
        shutil.copy2(f, dest / f.name)
    return len(files)


def copy_fonts(repo: pathlib.Path, out: pathlib.Path) -> int:
    src = repo / "assets" / "fonts" / "web"
    dest = out / "fonts"
    dest.mkdir(parents=True, exist_ok=True)
    n = 0
    for f in sorted(src.iterdir()):
        if f.suffix.lower() in {".ttf", ".otf"}:
            shutil.copy2(f, dest / f.name)
            n += 1
    return n


def copy_demo_images(repo: pathlib.Path, out: pathlib.Path) -> int:
    # 官网其他区域仍在引用的 8 张原有示范素材（文章封面/插图也继续用它们）。
    dest = out / "demo-assets" / "showcase"
    dest.mkdir(parents=True, exist_ok=True)
    for name in LEGACY_DEMO_IMAGES:
        src = repo / "assets" / "showcase" / name
        if not src.is_file():
            sys.exit(f"缺少演示素材：{src}")
        shutil.copy2(src, dest / name)
    # 图库精选的 24 张 Unsplash 摄影：源文件放在 assets/showcase/web/，
    # 演示包里拍平到 showcase/ 根目录（与 web_demo.rs 登记的原始文件名一致）。
    web = sorted((repo / "assets" / "showcase" / "web").glob("*.webp"))
    if len(web) < 24:
        sys.exit(f"assets/showcase/web 下只有 {len(web)} 张 WebP，网页演示图库需要 24 张")
    for src in web:
        shutil.copy2(src, dest / src.name)
    return len(LEGACY_DEMO_IMAGES) + len(web)


def encode_thumb(src: pathlib.Path, dest: pathlib.Path) -> tuple[int, int, int]:
    """把内置样本缩到 <=720px 的轻量 WebP；与素材库缩略图同一套质量阶梯。"""
    from PIL import Image

    with Image.open(src) as opened:
        source = opened.convert("RGB")
    scaled = source
    if max(source.size) > THUMB_MAX_EDGE:
        scale = THUMB_MAX_EDGE / max(source.size)
        scaled = source.resize(
            (max(1, round(source.width * scale)), max(1, round(source.height * scale))),
            Image.Resampling.LANCZOS,
        )
    data = b""
    for quality in THUMB_QUALITIES:
        buffer = io.BytesIO()
        scaled.save(buffer, format="WEBP", quality=quality, method=6)
        data = buffer.getvalue()
        if len(data) <= THUMB_MAX_BYTES:
            break
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(data)
    return scaled.width, scaled.height, len(data)


def make_demo_thumbs(out: pathlib.Path) -> int:
    """为内置 24 图与 8 张封面/插图生成列表缩略图（`showcase/thumbs/*.webp`）。

    外置素材库构建时 `web_demo_showcase.py` 会另行生成 `images/thumbs/`；
    这里的 `thumbs/` 只服务无外置 kit 的内置回退，避免列表直接解码 1150px 原图。
    没有 Pillow 时退化为原图副本并告警：功能不受影响，仅失去轻量优化。
    """
    root = out / "demo-assets" / "showcase"
    dest = root / "thumbs"
    dest.mkdir(parents=True, exist_ok=True)
    sources = [root / name for name in LEGACY_DEMO_IMAGES] + sorted(root.glob("*.webp"))
    try:
        from PIL import Image  # noqa: F401
    except ImportError:
        for src in sources:
            shutil.copyfile(src, dest / f"{src.stem}.webp")
        print(
            f"警告：未安装 Pillow，{len(sources)} 张内置缩略图回退为原图副本（体积优化失效）",
            file=sys.stderr,
        )
        return len(sources)
    total = 0
    max_edge = 0
    for src in sources:
        width, height, size = encode_thumb(src, dest / f"{src.stem}.webp")
        total += size
        max_edge = max(max_edge, width, height)
    print(
        f"builtin thumbs: {len(sources)} 张，总 {total / 1024:.1f} KB，"
        f"均 {total / len(sources) / 1024:.1f} KB，最大边 {max_edge}"
    )
    return len(sources)



def main() -> None:
    if len(sys.argv) != 2:
        sys.exit("用法：web_demo_assets.py <website/demo>")
    repo = pathlib.Path(__file__).resolve().parent.parent
    out = pathlib.Path(sys.argv[1]).resolve()
    icons = copy_icons(repo, out)
    fonts = copy_fonts(repo, out)
    images = copy_demo_images(repo, out)
    thumbs = make_demo_thumbs(out)
    print(f"web-demo assets: {icons} icons, {fonts} fonts, {images} images, {thumbs} thumbs")


if __name__ == "__main__":
    main()
