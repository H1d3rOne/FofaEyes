#!/usr/bin/env python3
"""生成 FofaEyes 应用图标。

设计直接取自界面左上角的品牌标记：一个横向椭圆轮廓 + 中心圆点（极简「眼睛」）。
把它放大到应用图标尺寸，放到圆角 squircle 背景上并做适度精修：

- macOS：squircle 占画布 80%（inset=100），符合 Apple 图标规范，自带圆角
- Windows：squircle 近全幅（inset=48），同样圆角，避免在小尺寸下显得过小

依赖（仅构建时需要，运行时不需要）：
    rsvg-convert  (brew install librsvg)
    iconutil      (macOS 自带)

用法：
    python3 build_icons.py
"""

import math
import os
import shutil
import struct
import subprocess

ICONS_DIR = os.path.dirname(os.path.abspath(__file__))
BUILD_DIR = os.path.join(ICONS_DIR, ".build")

# 基准：macOS 规范下 squircle 半边长 = 512 - 100 = 412
BASE_HALF = 412.0


def squircle_path(cx, cy, half, n=4.0, steps=240):
    """用 superellipse 生成 squircle 路径（n=4 接近 Apple 图标圆角）。"""
    pts = []
    for i in range(steps):
        t = 2.0 * math.pi * i / steps
        ct, st = math.cos(t), math.sin(t)
        x = cx + half * math.copysign(abs(ct) ** (2.0 / n), ct)
        y = cy + half * math.copysign(abs(st) ** (2.0 / n), st)
        pts.append((x, y))
    return "M " + " L ".join(f"{x:.2f},{y:.2f}" for x, y in pts) + " Z"


# 界面左上角的品牌标记：横向椭圆 + 中心圆点，比例 22:14 ≈ 1.57:1
EYE_RX = 250.0
EYE_RY = 159.0
PUPIL_R = 66.0


def make_svg(inset):
    half = 512.0 - inset
    sq = squircle_path(512, 512, half)
    scale = half / BASE_HALF
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <!-- 白底：与界面左上角的浅色背景一致 -->
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#ffffff"/>
      <stop offset="100%" stop-color="#f4f8f6"/>
    </linearGradient>
    <!-- 品牌绿：与 .brand-mark 的 #0f6e56 一致 -->
    <linearGradient id="eye" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#198765"/>
      <stop offset="100%" stop-color="#0f6e56"/>
    </linearGradient>
  </defs>

  <!-- 背景 squircle（自带圆角，macOS / Windows 通用） -->
  <path d="{sq}" fill="url(#bg)" stroke="#dce8e2" stroke-width="4"/>

  <!-- 放大后的品牌标记：绿色椭圆环 + 绿色中心圆点 -->
  <g transform="translate(512 512) scale({scale:.5f}) translate(-512 -512)">
    <!-- 椭圆轮廓：对应 .brand-mark 的 2px 绿边 -->
    <ellipse cx="512" cy="512" rx="{EYE_RX:.0f}" ry="{EYE_RY:.0f}"
             fill="none" stroke="url(#eye)" stroke-width="34"/>
    <!-- 中心圆点：对应 .brand-mark::after 的 6px 绿点 -->
    <circle cx="512" cy="512" r="{PUPIL_R:.0f}" fill="url(#eye)"/>
  </g>
</svg>
"""


def render(svg_path, out_path, size):
    subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size), "-o", out_path, svg_path],
        check=True,
    )


def make_ico(items, out_path):
    """把 PNG 打包成 ICO（Vista+ 支持 PNG 压缩条目）。items: [(size, path), ...]"""
    entries = []
    payload = b""
    offset = 6 + 16 * len(items)
    for size, path in items:
        png = open(path, "rb").read()
        dim = 0 if size >= 256 else size
        entries.append(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset))
        payload += png
        offset += len(png)
    with open(out_path, "wb") as fh:
        fh.write(struct.pack("<HHH", 0, 1, len(items)))
        fh.write(b"".join(entries))
        fh.write(payload)


def main():
    if shutil.which("rsvg-convert") is None:
        raise SystemExit("需要 rsvg-convert：brew install librsvg")
    if shutil.which("iconutil") is None:
        raise SystemExit("需要 iconutil（macOS 自带）")

    os.makedirs(BUILD_DIR, exist_ok=True)

    mac_svg = os.path.join(ICONS_DIR, "icon-macos.svg")
    win_svg = os.path.join(ICONS_DIR, "icon-windows.svg")
    with open(mac_svg, "w", encoding="utf-8") as fh:
        fh.write(make_svg(100))
    with open(win_svg, "w", encoding="utf-8") as fh:
        fh.write(make_svg(48))

    # macOS: iconset -> icns（各尺寸均带对称边距）
    iconset = os.path.join(BUILD_DIR, "FofaEyes.iconset")
    if os.path.isdir(iconset):
        shutil.rmtree(iconset)
    os.makedirs(iconset)
    mac_sizes = {
        "icon_16x16.png": 16,
        "icon_16x16@2x.png": 32,
        "icon_32x32.png": 32,
        "icon_32x32@2x.png": 64,
        "icon_128x128.png": 128,
        "icon_128x128@2x.png": 256,
        "icon_256x256.png": 256,
        "icon_256x256@2x.png": 512,
        "icon_512x512.png": 512,
        "icon_512x512@2x.png": 1024,
    }
    for name, size in mac_sizes.items():
        render(mac_svg, os.path.join(iconset, name), size)
    subprocess.run(
        ["iconutil", "-c", "icns", iconset, "-o", os.path.join(ICONS_DIR, "icon.icns")],
        check=True,
    )

    # Windows: 多尺寸 ico（近全幅圆角）
    ico_items = []
    for size in (16, 24, 32, 48, 64, 128, 256):
        p = os.path.join(BUILD_DIR, f"win_{size}.png")
        render(win_svg, p, size)
        ico_items.append((size, p))
        if size == 32:
            shutil.copy(p, os.path.join(ICONS_DIR, "32x32.png"))
        if size == 128:
            shutil.copy(p, os.path.join(ICONS_DIR, "128x128.png"))
        if size == 256:
            shutil.copy(p, os.path.join(ICONS_DIR, "128x128@2x.png"))
    make_ico(ico_items, os.path.join(ICONS_DIR, "icon.ico"))

    # 通用 PNG（Linux / Tauri 默认），用近全幅版本
    render(win_svg, os.path.join(ICONS_DIR, "icon.png"), 512)

    print("已生成：icon.icns / icon.ico / icon.png / 32x32.png / 128x128.png / 128x128@2x.png")
    print("保留矢量源文件：icon-macos.svg / icon-windows.svg")


if __name__ == "__main__":
    main()
