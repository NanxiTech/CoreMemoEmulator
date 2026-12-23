#!/usr/bin/env python3
"""生成 CoreMemoEmulator PS（PlayStation）演示程序：PS-X EXE 与可引导 ISO9660 镜像。

用途：在 Windows / Android 前端中快速验证 PS 核心的 CPU、GPU、SPU、手柄与光盘引导链路。
画面：深蓝背景 + 6 条彩色底栏 + 黄色三角形 + 15bit 纹理精灵（随方向键移动）+ 青色方块；
声音：按住 ✕（Cross / A 键）时 SPU 播放 ADPCM 方波提示音；
帧同步：轮询 I_STAT 的 VBLANK 位（每帧 60Hz）。

用法：
    python scripts/gen_demo_psx.py [输出目录，默认 target]
产出：
    <输出目录>/demo_psx.exe   PS-X EXE（可直接载入）
    <输出目录>/demo_psx.iso   ISO9660 光盘镜像（含 SYSTEM.CNF 与 PSX.EXE）
"""
import os
import struct
import sys

BASE = 0x80010000


class Mips:
    """极简 MIPS I 汇编器（仅覆盖演示程序需要的指令）。"""

    def __init__(self, base=BASE):
        self.base = base
        self.words = []
        self.labels = {}
        self.fixups = []

    def pc(self):
        return self.base + len(self.words) * 4

    def label(self, name):
        self.labels[name] = self.pc()
        return self

    def emit(self, w):
        self.words.append(w & 0xFFFFFFFF)
        return self

    def word(self, w):
        return self.emit(w)

    def bytes_padded(self, data):
        # 以 4 字节对齐后写入原始字节
        while len(data) % 4 != 0:
            data = data + b"\x00"
        for i in range(0, len(data), 4):
            self.words.append(struct.unpack_from("<I", data, i)[0])
        return self

    def align(self, boundary_words):
        while len(self.words) % boundary_words != 0:
            self.words.append(0)
        return self

    # ---- R 型 ----
    def rtype(self, rs, rt, rd, sa, funct):
        return self.emit((rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct)

    def addu(self, rd, rs, rt):
        return self.rtype(rs, rt, rd, 0, 0x21)

    def or_(self, rd, rs, rt):
        return self.rtype(rs, rt, rd, 0, 0x25)

    def sll(self, rd, rt, sa):
        return self.rtype(0, rt, rd, sa, 0x00)

    def srl(self, rd, rt, sa):
        return self.rtype(0, rt, rd, sa, 0x02)

    def jr(self, rs):
        return self.rtype(rs, 0, 0, 0, 0x08)

    def jalr(self, rd, rs):
        return self.rtype(rs, 0, rd, 0, 0x09)

    # ---- I 型 ----
    def itype(self, op, rs, rt, imm):
        return self.emit((op << 26) | (rs << 21) | (rt << 16) | (imm & 0xFFFF))

    def addiu(self, rt, rs, imm):
        return self.itype(0x09, rs, rt, imm)

    def slti(self, rt, rs, imm):
        return self.itype(0x0A, rs, rt, imm)

    def andi(self, rt, rs, imm):
        return self.itype(0x0C, rs, rt, imm)

    def ori(self, rt, rs, imm):
        return self.itype(0x0D, rs, rt, imm)

    def lui(self, rt, imm):
        return self.itype(0x0F, 0, rt, imm)

    def lw(self, rt, offset, rs):
        return self.itype(0x23, rs, rt, offset)

    def lhu(self, rt, offset, rs):
        return self.itype(0x25, rs, rt, offset)

    def sw(self, rt, offset, rs):
        return self.itype(0x2B, rs, rt, offset)

    def sh(self, rt, offset, rs):
        return self.itype(0x29, rs, rt, offset)

    def beq(self, rs, rt, target):
        self.fixups.append((len(self.words), "branch", target, rs, rt, 0x04))
        return self.emit(0)

    def bne(self, rs, rt, target):
        self.fixups.append((len(self.words), "branch", target, rs, rt, 0x05))
        return self.emit(0)

    def b(self, target):
        return self.beq(0, 0, target)

    def jal(self, target):
        self.fixups.append((len(self.words), "jal", target))
        return self.emit(0)

    # ---- 伪指令 ----
    def nop(self):
        return self.emit(0)

    def li(self, rt, value):
        value &= 0xFFFFFFFF
        if value <= 0x7FFF:
            return self.addiu(rt, 0, value)
        if value >= 0xFFFF8000:
            return self.addiu(rt, 0, value & 0xFFFF)
        self.lui(rt, value >> 16)
        if value & 0xFFFF:
            self.ori(rt, rt, value & 0xFFFF)
        return self

    def la(self, rt, label):
        self.fixups.append((len(self.words), "hi", label, rt))
        self.emit(0)
        self.fixups.append((len(self.words), "lo", label, rt))
        return self.emit(0)

    def link(self):
        for idx, kind, label, *args in self.fixups:
            if isinstance(label, int):
                target = label
            else:
                if label not in self.labels:
                    raise KeyError("未定义的标签: %s" % label)
                target = self.labels[label]
            if kind == "branch":
                rs, rt, op = args
                off = (target - (self.base + idx * 4 + 4)) >> 2
                self.words[idx] = (op << 26) | (rs << 21) | (rt << 16) | (off & 0xFFFF)
            elif kind == "jal":
                self.words[idx] = (0x03 << 26) | ((target >> 2) & 0x03FFFFFF)
            elif kind == "hi":
                rt = args[0]
                hi = (target >> 16) & 0xFFFF
                if target & 0x8000:
                    hi = (hi + 1) & 0xFFFF
                self.words[idx] = (0x0F << 26) | (rt << 16) | hi
            elif kind == "lo":
                rt = args[0]
                self.words[idx] = (0x0D << 26) | (rt << 21) | (rt << 16) | (target & 0xFFFF)
        return self


# 寄存器别名
ZERO, AT, V0, V1 = 0, 1, 2, 3
A0, A1, A2, A3 = 4, 5, 6, 7
T0, T1, T2, T3, T4 = 8, 9, 10, 11, 12
S0, S1, S2, S3, S4 = 16, 17, 18, 19, 20
RA = 31

IO = 0x1F800000  # 所有外设寄存器偏移均 < 0x8000，可用 16 位立即数访问


def build_program():
    m = Mips(BASE)

    # ---------------- 初始化 ----------------
    m.lui(S4, IO >> 16)

    # 控制台打印欢迎信息（HLE BIOS A0:0x3E puts）
    m.la(A0, "banner")
    m.addiu(T1, ZERO, 0x3E)
    m.jal(0x800000A0)
    m.nop()

    # GPU：开启显示、320x240 NTSC、显示起点 (0,0)
    m.lui(T0, 0x0300)
    m.sw(T0, 0x1814, S4)          # GP1 03h: display enable
    m.li(T0, 0x08000001)
    m.sw(T0, 0x1814, S4)          # GP1 08h: display mode = 320x240 NTSC 15bit
    m.li(T0, 0x05000000)
    m.sw(T0, 0x1814, S4)          # GP1 05h: display start (0,0)

    # 绘制区域 (0,0)-(319,239) 与偏移 0
    m.lui(T0, 0xE300)
    m.sw(T0, 0x1810, S4)
    m.li(T0, 0xE4000000 | (239 << 10) | 319)
    m.sw(T0, 0x1810, S4)
    m.lui(T0, 0xE500)
    m.sw(T0, 0x1810, S4)

    # 上传 16x16 15bit 纹理到 VRAM (512, 0)
    m.lui(T0, 0xA000)
    m.sw(T0, 0x1810, S4)
    m.lui(T0, 0x0200)
    m.sw(T0, 0x1810, S4)          # xy = (512, 0)
    m.lui(T0, 0x0010)
    m.ori(T0, T0, 0x0010)
    m.sw(T0, 0x1810, S4)          # wh = 16x16
    m.la(A0, "texture")
    m.addiu(A1, ZERO, 128)
    m.label("tex_loop")
    m.lw(T0, 0, A0)
    m.sw(T0, 0x1810, S4)
    m.addiu(A0, A0, 4)
    m.addiu(A1, A1, -1)
    m.bne(A1, ZERO, "tex_loop")
    m.nop()
    # 纹理页：tbx = 8（x=512），tby = 0，tpf = 2（15bit）→ 0x0108
    m.lui(T0, 0xE100)
    m.ori(T0, T0, 0x0108)
    m.sw(T0, 0x1810, S4)

    # SPU：上传 ADPCM 循环方波到 SPU RAM 0x1000
    m.addiu(T0, ZERO, 0x200)      # 传输地址 = 0x1000 / 8
    m.sh(T0, 0x1DA6, S4)
    m.la(A0, "adpcm")
    m.addiu(A1, ZERO, 8)          # 8 个 16bit 字 = 16 字节
    m.label("spu_loop")
    m.lhu(T0, 0, A0)
    m.sh(T0, 0x1DA8, S4)
    m.addiu(A0, A0, 2)
    m.addiu(A1, A1, -1)
    m.bne(A1, ZERO, "spu_loop")
    m.nop()
    # 主音量
    m.addiu(T0, ZERO, 0x3FFF)
    m.sh(T0, 0x1D80, S4)
    m.sh(T0, 0x1D82, S4)
    # 声道 0：音量 0x2000、音高 0.5x、起始地址 0x200、ADSR 快速起音 / 满保持
    m.addiu(T0, ZERO, 0x2000)
    m.sh(T0, 0x1C00, S4)
    m.sh(T0, 0x1C02, S4)
    m.addiu(T0, ZERO, 0x0800)
    m.sh(T0, 0x1C04, S4)
    m.addiu(T0, ZERO, 0x200)
    m.sh(T0, 0x1C06, S4)
    m.addiu(T0, ZERO, 0x7F0F)
    m.sh(T0, 0x1C08, S4)
    m.addiu(T0, ZERO, 0x1FFF)
    m.sh(T0, 0x1C0A, S4)
    # SPUCNT：使能 + 取消静音
    m.addiu(T0, ZERO, 0x8000)
    m.sh(T0, 0x1DAA, S4)

    # 状态：精灵坐标与声音开关
    m.addiu(S1, ZERO, 150)
    m.addiu(S2, ZERO, 100)
    m.addiu(S3, ZERO, 0)
    m.addiu(S0, ZERO, 0)

    # ---------------- 主循环 ----------------
    m.label("main_loop")
    # 等待 VBLANK（轮询 I_STAT bit0，写 1 清除）
    m.label("wait_vb")
    m.lw(T0, 0x1070, S4)
    m.andi(T0, T0, 1)
    m.beq(T0, ZERO, "wait_vb")
    m.nop()
    m.addiu(T0, ZERO, 1)
    m.sw(T0, 0x1070, S4)

    # 读取手柄（SIO0 数字手柄协议：01h 42h → 41h 5Ah lo hi）
    m.jal("read_pad")
    m.nop()

    # 方向键移动（v0 为低有效按键字）
    m.andi(T0, V0, 1 << 4)        # Up
    m.bne(T0, ZERO, "no_up")
    m.nop()
    m.addiu(S2, S2, -4)
    m.label("no_up")
    m.andi(T0, V0, 1 << 6)        # Down
    m.bne(T0, ZERO, "no_down")
    m.nop()
    m.addiu(S2, S2, 4)
    m.label("no_down")
    m.andi(T0, V0, 1 << 7)        # Left
    m.bne(T0, ZERO, "no_left")
    m.nop()
    m.addiu(S1, S1, -4)
    m.label("no_left")
    m.andi(T0, V0, 1 << 5)        # Right
    m.bne(T0, ZERO, "no_right")
    m.nop()
    m.addiu(S1, S1, 4)
    m.label("no_right")

    # 边界限制 x∈[8,296]，y∈[8,224]
    m.slti(T0, S1, 8)
    m.beq(T0, ZERO, "chk_x_hi")
    m.nop()
    m.addiu(S1, ZERO, 8)
    m.label("chk_x_hi")
    m.slti(T0, S1, 297)
    m.bne(T0, ZERO, "chk_y_lo")
    m.nop()
    m.addiu(S1, ZERO, 296)
    m.label("chk_y_lo")
    m.slti(T0, S2, 8)
    m.beq(T0, ZERO, "chk_y_hi")
    m.nop()
    m.addiu(S2, ZERO, 8)
    m.label("chk_y_hi")
    m.slti(T0, S2, 225)
    m.bne(T0, ZERO, "pad_sound")
    m.nop()
    m.addiu(S2, ZERO, 224)

    # 按住 Cross（bit14）时开启声音，松开时关闭
    m.label("pad_sound")
    m.andi(T0, V0, 1 << 14)
    m.bne(T0, ZERO, "sound_release")
    m.nop()
    m.bne(S3, ZERO, "sound_done")
    m.nop()
    m.addiu(T0, ZERO, 1)
    m.sh(T0, 0x1D88, S4)          # key on voice 0
    m.addiu(S3, ZERO, 1)
    m.b("sound_done")
    m.nop()
    m.label("sound_release")
    m.beq(S3, ZERO, "sound_done")
    m.nop()
    m.addiu(T0, ZERO, 1)
    m.sh(T0, 0x1D8C, S4)          # key off voice 0
    m.addiu(S3, ZERO, 0)
    m.label("sound_done")

    # ---- 绘制一帧 ----
    # 背景：深蓝填充 320x240
    m.li(T0, 0x02401810)          # GP0 02h + color(B=0x40,G=0x18,R=0x10)
    m.sw(T0, 0x1810, S4)
    m.sw(ZERO, 0x1810, S4)        # xy = (0,0)
    m.li(T0, 0x00F00140)          # wh = 320x240
    m.sw(T0, 0x1810, S4)

    # 底部 6 条彩带（y=180 起，每条高 10）
    m.la(A0, "bands")
    m.addiu(A1, ZERO, 180)
    m.addiu(A2, ZERO, 6)
    m.label("band_loop")
    m.lw(T0, 0, A0)
    m.lui(T1, 0x0200)
    m.or_(T0, T0, T1)
    m.sw(T0, 0x1810, S4)
    m.sll(T2, A1, 16)
    m.sw(T2, 0x1810, S4)
    m.lui(T2, 0x000A)
    m.ori(T2, T2, 0x0140)
    m.sw(T2, 0x1810, S4)
    m.addiu(A0, A0, 4)
    m.addiu(A1, A1, 10)
    m.addiu(A2, A2, -1)
    m.bne(A2, ZERO, "band_loop")
    m.nop()

    # 左上角黄色三角形 (40,40) (120,40) (80,90)
    m.li(T0, 0x2020E0F0)
    m.sw(T0, 0x1810, S4)
    m.li(T0, 0x00280028)
    m.sw(T0, 0x1810, S4)
    m.li(T0, 0x00280078)
    m.sw(T0, 0x1810, S4)
    m.li(T0, 0x005A0050)
    m.sw(T0, 0x1810, S4)

    # 15bit 纹理精灵 16x16（原始纹理输出）
    m.lui(T0, 0x6500)
    m.sw(T0, 0x1810, S4)
    m.sll(T1, S2, 16)
    m.or_(T1, T1, S1)
    m.sw(T1, 0x1810, S4)
    m.sw(ZERO, 0x1810, S4)        # uv=(0,0)
    m.lui(T0, 0x0010)
    m.ori(T0, T0, 0x0010)
    m.sw(T0, 0x1810, S4)

    # 精灵右下方的青色方块 8x8（纯色矩形）
    m.addiu(T2, S1, 16)
    m.addiu(T3, S2, 16)
    m.sll(T3, T3, 16)
    m.or_(T3, T3, T2)
    m.lui(T0, 0x60FF)
    m.ori(T0, T0, 0xFF00)
    m.sw(T0, 0x1810, S4)
    m.sw(T3, 0x1810, S4)
    m.lui(T0, 0x0008)
    m.ori(T0, T0, 0x0008)
    m.sw(T0, 0x1810, S4)

    m.addiu(S0, S0, 1)
    m.b("main_loop")
    m.nop()

    # ---------------- 手柄读取子程序 ----------------
    m.label("read_pad")
    m.addiu(T0, ZERO, 1)
    m.sw(T0, 0x1040, S4)          # 01h: 选中手柄
    m.nop()
    m.addiu(T0, ZERO, 0x42)
    m.sw(T0, 0x1040, S4)          # 42h: 读取
    m.nop()
    m.lw(T1, 0x1040, S4)          # 41h (ID 低字节)
    m.sw(ZERO, 0x1040, S4)
    m.nop()
    m.lw(T1, 0x1040, S4)          # 5Ah (ID 高字节)
    m.sw(ZERO, 0x1040, S4)
    m.nop()
    m.lw(T2, 0x1040, S4)          # 按键低字节
    m.sw(ZERO, 0x1040, S4)
    m.nop()
    m.lw(T3, 0x1040, S4)          # 按键高字节
    m.sll(T3, T3, 8)
    m.or_(V0, T2, T3)
    m.jr(RA)
    m.nop()

    # ---------------- 数据段 ----------------
    m.align(256)                  # 对齐到 1KB
    m.label("texture")
    # 16x16 15bit 纹理：圆形渐变 + 白色边框
    tex = []
    for y in range(16):
        for x in range(16):
            if x in (0, 15) or y in (0, 15):
                c = 0x7FFF  # 白
            else:
                dx = x - 7.5
                dy = y - 7.5
                d = (dx * dx + dy * dy) ** 0.5
                if d > 7.2:
                    c = 0x0000
                else:
                    r = int(31 * (1.0 - d / 7.5))
                    g = int(31 * (d / 7.5))
                    b = 31 - r
                    c = (b << 10) | (g << 5) | r
            tex.append(c)
    for i in range(0, len(tex), 2):
        m.word(tex[i] | (tex[i + 1] << 16))

    m.label("adpcm")
    # header=0x00 (shift 0, filter 0), flags=0x07 (loop start + end + repeat)
    # 14 个 +7 nibble 与 14 个 -8 nibble → 28 采样方波
    adpcm = bytes([0x00, 0x07] + [0x77] * 7 + [0x88] * 7)
    for i in range(0, len(adpcm), 2):
        m.word(adpcm[i] | (adpcm[i + 1] << 8))

    m.label("bands")
    for c in (0x0000FF, 0x0080FF, 0x00FFFF, 0x00FF00, 0xFFFF00, 0xFF00FF):
        m.word(c)

    m.label("banner")
    banner = b"CoreMemoEmulator PS1 demo\nD-Pad: move sprite   Cross: beep\n"
    m.bytes_padded(banner)

    m.link()
    payload = b"".join(struct.pack("<I", w) for w in m.words)
    return payload, m.labels


def build_exe(payload):
    entry = BASE
    header = bytearray(0x800)
    header[0:8] = b"PS-X EXE"
    struct.pack_into("<I", header, 0x10, entry)       # pc
    struct.pack_into("<I", header, 0x14, 0x80100000)  # gp
    struct.pack_into("<I", header, 0x18, entry)       # t_addr
    struct.pack_into("<I", header, 0x1C, len(payload))  # t_size
    struct.pack_into("<I", header, 0x30, 0x801FFF00)  # sp
    header[0x4C:0x4C + 8] = b"COREMEMO"
    return bytes(header) + payload


def build_iso(exe):
    SEC = 2048
    cnf = b"BOOT = cdrom:\\PSX.EXE;1\r\nTCB = 4\r\nEVENT = 10\r\nSTACK = 801FFFF0\r\n"
    root_lba, cnf_lba, exe_lba = 18, 19, 20
    exe_sectors = (len(exe) + SEC - 1) // SEC
    total = 20 + exe_sectors
    iso = bytearray(total * SEC)

    # ---- PVD（扇区 16） ----
    p = 16 * SEC
    iso[p] = 1
    iso[p + 1:p + 6] = b"CD001"
    iso[p + 6] = 1
    iso[p + 8:p + 40] = b" " * 32
    iso[p + 40:p + 72] = b" " * 32
    iso[p + 40:p + 40 + len(b"COREMEMO_PS")] = b"COREMEMO_PS"
    struct.pack_into("<I", iso, p + 80, total)
    struct.pack_into(">I", iso, p + 84, total)
    struct.pack_into("<H", iso, p + 128, SEC)
    struct.pack_into(">H", iso, p + 130, SEC)
    r = p + 156
    iso[r] = 34
    struct.pack_into("<I", iso, r + 2, root_lba)
    struct.pack_into(">I", iso, r + 6, root_lba)
    struct.pack_into("<I", iso, r + 10, SEC)
    struct.pack_into(">I", iso, r + 14, SEC)
    iso[r + 25] = 0x02
    struct.pack_into("<H", iso, r + 28, 1)
    struct.pack_into(">H", iso, r + 30, 1)
    iso[r + 32] = 1
    iso[r + 33] = 0
    iso[p + 881] = 1

    # ---- 卷描述符终止符（扇区 17） ----
    t = 17 * SEC
    iso[t] = 255
    iso[t + 1:t + 6] = b"CD001"
    iso[t + 6] = 1

    # ---- 根目录（扇区 18） ----
    d = bytearray()

    def push(name, lba, size, is_dir):
        rec = bytearray(33 + len(name))
        length = len(rec) + (len(rec) % 2)
        rec[0] = length
        struct.pack_into("<I", rec, 2, lba)
        struct.pack_into(">I", rec, 6, lba)
        struct.pack_into("<I", rec, 10, size)
        struct.pack_into(">I", rec, 14, size)
        rec[25] = 0x02 if is_dir else 0
        struct.pack_into("<H", rec, 28, 1)
        struct.pack_into(">H", rec, 30, 1)
        rec[32] = len(name)
        rec[33:33 + len(name)] = name
        d.extend(rec + b"\x00" * (length - len(rec)))

    push(b"\x00", root_lba, SEC, True)
    push(b"\x01", root_lba, SEC, True)
    push(b"SYSTEM.CNF;1", cnf_lba, len(cnf), False)
    push(b"PSX.EXE;1", exe_lba, len(exe), False)
    off = root_lba * SEC
    iso[off:off + len(d)] = d

    off = cnf_lba * SEC
    iso[off:off + len(cnf)] = cnf
    off = exe_lba * SEC
    iso[off:off + len(exe)] = exe
    return bytes(iso)


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else "target"
    os.makedirs(out_dir, exist_ok=True)
    payload, labels = build_program()
    exe = build_exe(payload)
    iso = build_iso(exe)
    exe_path = os.path.join(out_dir, "demo_psx.exe")
    iso_path = os.path.join(out_dir, "demo_psx.iso")
    with open(exe_path, "wb") as f:
        f.write(exe)
    with open(iso_path, "wb") as f:
        f.write(iso)
    print("已生成: %s (%d 字节, 代码 %d 字节)" % (exe_path, len(exe), len(payload)))
    print("已生成: %s (%d 字节)" % (iso_path, len(iso)))
    print("关键标签: %s" % ", ".join("%s=0x%08X" % (k, labels[k]) for k in ("main_loop", "read_pad", "texture", "adpcm", "banner")))


if __name__ == "__main__":
    main()
