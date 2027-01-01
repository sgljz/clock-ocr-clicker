#!/usr/bin/env python3
"""生成「攻防自动排队-获取游戏时间自定义时间版-Rust」多尺寸 ICO（纯标准库，无第三方依赖）。"""
import math
import os
import struct
import zlib

S = 256
BGRA = bytearray(S * S * 4)


def set_px(x, y, rgb, alpha=255):
    if 0 <= x < S and 0 <= y < S:
        i = (y * S + x) * 4
        BGRA[i] = rgb[2]
        BGRA[i + 1] = rgb[1]
        BGRA[i + 2] = rgb[0]
        BGRA[i + 3] = alpha


def in_rounded(x, y, x0, y0, x1, y1, r):
    if not (x0 <= x < x1 and y0 <= y < y1):
        return False
    dx = max(x0 + r - x, 0, x - (x1 - r - 1))
    dy = max(y0 + r - y, 0, y - (y1 - r - 1))
    return dx * dx + dy * dy <= r * r


def blend_px(x, y, rgb, cov):
    """cov: 0..1 覆盖度，与底图做 alpha 混合。"""
    if cov <= 0:
        return
    if cov > 1:
        cov = 1.0
    i = (y * S + x) * 4
    cur = (BGRA[i + 2], BGRA[i + 1], BGRA[i])
    out = tuple(int(round(cur[c] * (1 - cov) + rgb[c] * cov)) for c in range(3))
    set_px(x, y, out)


def ring_cov(dist, r, thick):
    """圆环（半径 r、线宽 thick）抗锯齿覆盖度。"""
    half = thick / 2.0
    d = abs(dist - r)
    if d >= half + 0.5:
        return 0.0
    if d <= half - 0.5:
        return 1.0
    return half + 0.5 - d


def seg_cov(px, py, ax, ay, bx, by, thick):
    """线段（端点 a-b、线宽 thick）抗锯齿覆盖度。"""
    vx, vy = bx - ax, by - ay
    wx, wy = px - ax, py - ay
    L2 = vx * vx + vy * vy
    t = 0.0 if L2 == 0 else max(0.0, min(1.0, (wx * vx + wy * vy) / L2))
    cx, cy = ax + t * vx, ay + t * vy
    d = math.hypot(px - cx, py - cy)
    half = thick / 2.0
    if d >= half + 0.5:
        return 0.0
    if d <= half - 0.5:
        return 1.0
    return half + 0.5 - d


# 1) 深蓝渐变圆角底 + 亮蓝描边
for y in range(S):
    t = y / (S - 1)
    grad = (int(13 + 26 * t), int(29 + 40 * t), int(54 + 60 * t))
    for x in range(S):
        if in_rounded(x, y, 6, 6, 250, 250, 52):
            if in_rounded(x, y, 10, 10, 246, 246, 48):
                set_px(x, y, grad)
            else:
                set_px(x, y, (74, 146, 226))
        else:
            set_px(x, y, (0, 0, 0), 0)

# 2) 黄色四角扫描框
YELLOW = (255, 214, 74)
for cx, cy, sx, sy in [(42, 42, 1, 1), (214, 42, -1, 1), (42, 214, 1, -1), (214, 214, -1, -1)]:
    for d in range(0, 40):
        for w in range(0, 9):
            for ox, oy in [(d, w), (w, d)]:
                x = cx + sx * ox
                y = cy + sy * oy
                if 0 <= x < S and 0 <= y < S:
                    set_px(x, y, YELLOW)

# 3) 时钟：浅色表盘环 + 指针 + 中心轴
CX, CY, R = 128.0, 132.0, 62.0
WHITE = (236, 244, 255)
HAND = (255, 255, 255)
CENTER = (255, 214, 74)
for y in range(S):
    for x in range(S):
        px, py = x + 0.5, y + 0.5
        dist = math.hypot(px - CX, py - CY)
        # 表盘内圈轻底色（比背景略亮）
        if dist < R - 7:
            blend_px(x, y, (28, 52, 86), 1.0)
        c = ring_cov(dist, R, 13.0)
        if c > 0:
            blend_px(x, y, WHITE, c)
        # 12 个刻度：4 个主刻度更粗
        ang = math.atan2(py - CY, px - CX)
        for k in range(12):
            a = math.radians(k * 30.0 - 90.0)
            major = (k % 3 == 0)
            r_in = R - (30 if major else 22)
            r_out = R - 15
            ax, ay = CX + math.cos(a) * r_in, CY + math.sin(a) * r_in
            bx, by = CX + math.cos(a) * r_out, CY + math.sin(a) * r_out
            if min(px, py) > 50:
                sc = seg_cov(px, py, ax, ay, bx, by, 7.0 if major else 4.0)
                if sc > 0:
                    blend_px(x, y, WHITE, sc * 0.9)
        # 指针：分针竖直向上（12 点），时针指向约 4 点方向
        mc = seg_cov(px, py, CX, CY, CX, CY - 40, 11.0)
        if mc > 0:
            blend_px(x, y, HAND, mc)
        ha = math.radians(118.0)
        hx, hy = CX + math.cos(ha) * 32, CY + math.sin(ha) * 32
        hc = seg_cov(px, py, CX, CY, hx, hy, 14.0)
        if hc > 0:
            blend_px(x, y, HAND, hc)
        # 中心轴
        dc = math.hypot(px - CX, py - CY)
        if dc <= 9.5:
            blend_px(x, y, CENTER, 1.0)
        elif dc <= 11.5:
            blend_px(x, y, (12, 24, 44), 1.0)

# 4) 右下角绿色就绪圆点
for y in range(168, 210):
    for x in range(168, 210):
        d2 = (x - 189) ** 2 + (y - 189) ** 2
        if d2 <= 15 * 15:
            set_px(x, y, (12, 24, 44))
        if d2 <= 11 * 11:
            set_px(x, y, (52, 224, 138))


def downsample(size):
    out = bytearray(size * size * 4)
    step = S / size
    for y in range(size):
        for x in range(size):
            x0, x1 = int(x * step), max(int(x * step) + 1, int((x + 1) * step))
            y0, y1 = int(y * step), max(int(y * step) + 1, int((y + 1) * step))
            acc = [0, 0, 0, 0]
            n = 0
            for sy in range(y0, min(y1, S)):
                for sx in range(x0, min(x1, S)):
                    i = (sy * S + sx) * 4
                    for c in range(4):
                        acc[c] += BGRA[i + c]
                    n += 1
            o = (y * size + x) * 4
            for c in range(4):
                out[o + c] = acc[c] // n
    return out


def dib_entry(size, bgra):
    h = size
    ihdr = struct.pack('<IiiHHIIiiII', 40, size, h * 2, 1, 32, 0, size * h * 4, 0, 0, 0, 0)
    rows = bytearray()
    for y in range(h - 1, -1, -1):  # bottom-up
        rows += bgra[y * size * 4:(y + 1) * size * 4]
    and_row = ((size + 31) // 32) * 4
    and_mask = bytes(and_row * h)  # 全 0：使用 alpha 通道
    return ihdr + bytes(rows) + and_mask


def png_rgba(size, bgra):
    raw = bytearray()
    for y in range(size):
        raw.append(0)
        row = bgra[y * size * 4:(y + 1) * size * 4]
        for i in range(0, len(row), 4):
            raw += bytes((row[i + 2], row[i + 1], row[i], row[i + 3]))

    def chunk(tag, data):
        body = tag + data
        return struct.pack('>I', len(data)) + body + struct.pack('>I', zlib.crc32(body) & 0xFFFFFFFF)

    return (b'\x89PNG\r\n\x1a\n'
            + chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(bytes(raw), 9))
            + chunk(b'IEND', b''))


here = os.path.dirname(os.path.abspath(__file__))
sizes = [16, 32, 48, 256]
entries = []
blobs = []
offset = 6 + 16 * len(sizes)
for s in sizes:
    bgra = downsample(s)
    blob = dib_entry(s, bgra)
    entries.append(struct.pack('<BBBBHHII', s if s < 256 else 0, s if s < 256 else 0,
                               0, 0, 1, 32, len(blob), offset))
    blobs.append(blob)
    offset += len(blob)
ico = struct.pack('<HHH', 0, 1, len(sizes)) + b''.join(entries) + b''.join(blobs)
with open(os.path.join(here, 'icon.ico'), 'wb') as f:
    f.write(ico)
with open(os.path.join(here, 'icon_preview.png'), 'wb') as f:
    f.write(png_rgba(S, BGRA))
with open(os.path.join(here, 'icon.rc'), 'w', encoding='ascii') as f:
    f.write('1 ICON "icon.ico"\n')
print('icon.ico:', len(ico), 'bytes, sizes:', sizes)
