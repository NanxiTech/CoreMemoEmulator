#!/usr/bin/env python3
"""生成 Android TV 横幅（320x180，res/drawable-xhdpi/tv_banner.png）。

纯标准库实现（zlib + struct），不依赖 Pillow：
以应用图标（mipmap-xxxhdpi/ic_launcher.png）为素材，等比缩放到横幅左侧，
右侧用 5x7 点阵字形绘制 "CoreMemoEmulator" 与 "TV" 字样。
若后续有更好素材，直接替换 apps/android/app/src/main/res/drawable-xhdpi/tv_banner.png 即可。
"""
import os
import struct
import zlib

W, H = 320, 180
BG_TOP = (22, 27, 40)
BG_BOTTOM = (12, 15, 22)
PRIMARY = (79, 141, 253)
ACCENT = (255, 183, 77)
TEXT = (242, 245, 250)
DIM = (154, 166, 184)

FONT = {
    'C': ["01110", "10001", "10000", "10000", "10000", "10001", "01110"],
    'o': ["00000", "00000", "01110", "10001", "10001", "10001", "01110"],
    'r': ["00000", "00000", "10110", "11001", "10000", "10000", "10000"],
    'e': ["00000", "00000", "01110", "10001", "11111", "10000", "01110"],
    'E': ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
    'M': ["10001", "11011", "10101", "10101", "10001", "10001", "10001"],
    'm': ["00000", "00000", "11010", "10101", "10101", "10001", "10001"],
    'm2': ["00000", "00000", "11010", "10101", "10101", "10001", "10001"],
    'u': ["00000", "00000", "10001", "10001", "10001", "10011", "01101"],
    'l': ["01100", "00100", "00100", "00100", "00100", "00100", "01110"],
    'a': ["00000", "00000", "01110", "00001", "01111", "10001", "01111"],
    't': ["00100", "00100", "11111", "00100", "00100", "00100", "00011"],
    'T': ["11111", "00100", "00100", "00100", "00100", "00100", "00100"],
    'V': ["10001", "10001", "10001", "10001", "01010", "01010", "00100"],
}


def read_png(path):
    """读取 8 位 RGB / RGBA 非隔行 PNG，返回 (宽, 高, RGB 字节列表)。"""
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a png"
    pos = 8
    idat = b""
    w = h = color = 0
    while pos < len(data):
        ln = struct.unpack(">I", data[pos:pos + 4])[0]
        tag = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if tag == b"IHDR":
            w, h, bit, color, _, _, inter = struct.unpack(">IIBBBBB", body)
            assert bit == 8 and inter == 0 and color in (2, 6), "unsupported png"
        elif tag == b"IDAT":
            idat += body
        elif tag == b"IEND":
            break
    bpp = 3 if color == 2 else 4
    raw = zlib.decompress(idat)
    stride = w * bpp
    out = bytearray(w * h * 3)
    prev = bytearray(stride)
    i = 0
    for y in range(h):
        f = raw[i]
        i += 1
        line = bytearray(raw[i:i + stride])
        i += stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 0xFF
            elif f == 2:
                line[x] = (line[x] + b) & 0xFF
            elif f == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 0xFF
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 0xFF
        for x in range(w):
            si = x * bpp
            di = (y * w + x) * 3
            if bpp == 3:
                out[di:di + 3] = line[si:si + 3]
            else:
                # RGBA → 按 alpha 混合到深色底
                r, g, b_, al = line[si], line[si + 1], line[si + 2], line[si + 3]
                out[di] = (r * al + 16 * (255 - al)) // 255
                out[di + 1] = (g * al + 19 * (255 - al)) // 255
                out[di + 2] = (b_ * al + 26 * (255 - al)) // 255
        prev = line
    return w, h, out


def blend_pixel(buf, x, y, color, alpha=1.0):
    if 0 <= x < W and 0 <= y < H:
        i = (y * W + x) * 3
        if alpha >= 1.0:
            buf[i:i + 3] = bytes(color)
        else:
            buf[i] = int(buf[i] * (1 - alpha) + color[0] * alpha)
            buf[i + 1] = int(buf[i + 1] * (1 - alpha) + color[1] * alpha)
            buf[i + 2] = int(buf[i + 2] * (1 - alpha) + color[2] * alpha)


def draw_text(buf, text, x, y, scale, color, spacing=1):
    cx = x
    for ch in text:
        glyph = FONT[ch]
        for gy, row in enumerate(glyph):
            for gx, bit in enumerate(row):
                if bit == '1':
                    for dy in range(scale):
                        for dx in range(scale):
                            blend_pixel(buf, cx + gx * scale + dx, y + gy * scale + dy, color)
        cx += (5 + spacing) * scale
    return cx


def build(icon_path):
    buf = bytearray(W * H * 3)
    # 纵向渐变背景 + 左下角蓝色微光
    for y in range(H):
        t = y / (H - 1)
        base = tuple(int(BG_TOP[k] * (1 - t) + BG_BOTTOM[k] * t) for k in range(3))
        for x in range(W):
            glow = max(0.0, 1.0 - ((x - 40) ** 2 + (y - 150) ** 2) ** 0.5 / 150.0) * 0.20
            c = tuple(min(255, int(base[k] + PRIMARY[k] * glow)) for k in range(3))
            i = (y * W + x) * 3
            buf[i:i + 3] = bytes(c)

    # 左侧应用图标（等比缩放到 128x128，最近邻）
    iw, ih, ipix = read_png(icon_path)
    target = 128
    ox, oy = 10, (H - target) // 2
    for ty in range(target):
        sy = ty * ih // target
        for tx in range(target):
            sx = tx * iw // target
            si = (sy * iw + sx) * 3
            di = ((oy + ty) * W + (ox + tx)) * 3
            buf[di:di + 3] = ipix[si:si + 3]

    # 右侧文字
    # "CoreMemoEmulator"：16 字符 × 5 格 × 2px = 160px 宽（tx=148 → 308，留 12px 边距）
    tx = 148
    end = draw_text(buf, "CoreMemoEmulator", tx, 58, 2, TEXT, spacing=0)
    # 强调线 + TV 徽标
    for y in range(74, 77):
        for x in range(tx, end):
            blend_pixel(buf, x, y, ACCENT)
    draw_text(buf, "TV", tx, 88, 4, ACCENT)
    return bytes(buf)


def write_png(path, rgb):
    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + rgb[y * W * 3:(y + 1) * W * 3] for y in range(H))
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


if __name__ == "__main__":
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    icon = os.path.join(root, "apps/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png")
    out = os.path.join(root, "apps/android/app/src/main/res/drawable-xhdpi/tv_banner.png")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    write_png(out, build(icon))
    print("wrote", out)
