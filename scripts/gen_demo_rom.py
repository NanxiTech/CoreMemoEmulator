#!/usr/bin/env python3
"""生成 CoreMemoEmulator FC 冒烟测试 ROM（NROM-256 / mapper 0，32KB PRG + 8KB CHR）。

用途：在 Android 模拟器 / 真机上快速验证渲染、音频、手柄输入等链路。
画面：彩色砖块背景 + 4 个球形精灵；方向键 / 虚拟手柄移动精灵，按住 A 键方波音调升高。

用法：python scripts/gen_demo_rom.py [输出路径，默认 target/demo.nes]
"""
import os
import sys

BASE = 0x8000


class Asm:
    def __init__(self, base=BASE):
        self.base = base
        self.code = bytearray()
        self.labels = {}
        self.fixups = []  # (pos, kind, label)

    def pc(self):
        return self.base + len(self.code)

    def label(self, name):
        self.labels[name] = self.pc()
        return self

    def emit(self, *bs):
        self.code.extend(bs)
        return self

    # ---- 寻址 ----
    def imp(self, op):
        return self.emit(op)

    def imm(self, op, v):
        return self.emit(op, v & 0xFF)

    def zp(self, op, a):
        return self.emit(op, a & 0xFF)

    def abs(self, op, a):
        return self.emit(op, a & 0xFF, (a >> 8) & 0xFF)

    def abs_label(self, op, name):
        self.fixups.append((len(self.code) + 1, "abs", name))
        return self.emit(op, 0, 0)

    def branch(self, op, name):
        self.fixups.append((len(self.code) + 1, "rel", name))
        return self.emit(op, 0)

    # ---- 指令 ----
    def sei(self): return self.imp(0x78)
    def cld(self): return self.imp(0xD8)
    def clc(self): return self.imp(0x18)
    def sec(self): return self.imp(0x38)
    def txs(self): return self.imp(0x9A)
    def tax(self): return self.imp(0xAA)
    def txa(self): return self.imp(0x8A)
    def tay(self): return self.imp(0xA8)
    def tya(self): return self.imp(0x98)
    def inx(self): return self.imp(0xE8)
    def iny(self): return self.imp(0xC8)
    def dex(self): return self.imp(0xCA)
    def dey(self): return self.imp(0x88)
    def pha(self): return self.imp(0x48)
    def pla(self): return self.imp(0x68)
    def rti(self): return self.imp(0x40)

    def lda_i(self, v): return self.imm(0xA9, v)
    def ldx_i(self, v): return self.imm(0xA2, v)
    def ldy_i(self, v): return self.imm(0xA0, v)
    def and_i(self, v): return self.imm(0x29, v)
    def cmp_i(self, v): return self.imm(0xC9, v)
    def cpx_i(self, v): return self.imm(0xE0, v)
    def cpy_i(self, v): return self.imm(0xC0, v)
    def adc_i(self, v): return self.imm(0x69, v)
    def sbc_i(self, v): return self.imm(0xE9, v)

    def lda_z(self, a): return self.zp(0xA5, a)
    def sta_z(self, a): return self.zp(0x85, a)
    def inc_z(self, a): return self.zp(0xE6, a)
    def dec_z(self, a): return self.zp(0xC6, a)
    def sta_zx(self, a): return self.zp(0x95, a)

    def lda_a(self, a): return self.abs(0xAD, a)
    def sta_a(self, a): return self.abs(0x8D, a)
    def sta_ax(self, a): return self.abs(0x9D, a)
    def stx_a(self, a): return self.abs(0x8E, a)
    def bit_a(self, a): return self.abs(0x2C, a)
    def jmp(self, a): return self.abs(0x4C, a)

    def lda_ax_label(self, name):
        self.fixups.append((len(self.code) + 1, "abs", name))
        return self.emit(0xBD, 0, 0)  # LDA abs,X

    def jmp_l(self, name):
        return self.abs_label(0x4C, name)

    def bne(self, name): return self.branch(0xD0, name)
    def beq(self, name): return self.branch(0xF0, name)
    def bpl(self, name): return self.branch(0x10, name)
    def bmi(self, name): return self.branch(0x30, name)

    def resolve(self):
        code = bytearray(self.code)
        for pos, kind, name in self.fixups:
            target = self.labels[name]
            if kind == "abs":
                code[pos] = target & 0xFF
                code[pos + 1] = (target >> 8) & 0xFF
            else:
                next_pc = self.base + pos + 1
                off = target - next_pc
                if not -128 <= off <= 127:
                    raise ValueError("分支越界: %s (%d)" % (name, off))
                code[pos] = off & 0xFF
        return bytes(code)


def build_program():
    a = Asm(BASE)

    a.label("reset")
    a.sei().cld()
    a.ldx_i(0x40).stx_a(0x4017)        # 关闭帧计数 IRQ
    a.ldx_i(0xFF).txs()
    a.inx()                             # X = 0
    a.stx_a(0x2000)                     # 关闭 NMI
    a.stx_a(0x2001)                     # 关闭渲染
    a.stx_a(0x4010)                     # 关闭 DMC IRQ
    a.label("vbl1")
    a.bit_a(0x2002).bpl("vbl1")

    # 清空 OAM 缓冲（$0200-$02FF 填 $F0 隐藏所有精灵）
    a.lda_i(0xF0).ldx_i(0)
    a.label("clr_oam")
    a.sta_ax(0x0200)
    a.inx()
    a.bne("clr_oam")

    # 写入初始精灵数据（4 个精灵 × 4 字节）
    a.ldx_i(0)
    a.label("spr_init")
    a.lda_ax_label("spr_data")
    a.sta_ax(0x0200)
    a.inx()
    a.cpx_i(16)
    a.bne("spr_init")

    # 载入调色板（$3F00，32 字节）
    a.lda_i(0x3F).sta_a(0x2006)
    a.lda_i(0x00).sta_a(0x2006)
    a.ldx_i(0)
    a.label("pal_loop")
    a.lda_ax_label("pal_data")
    a.sta_a(0x2007)
    a.inx()
    a.cpx_i(32)
    a.bne("pal_loop")

    # 填充名称表 + 属性表（1024 字节 = 16 × 64 字节图案）
    a.lda_i(0x20).sta_a(0x2006)
    a.lda_i(0x00).sta_a(0x2006)
    a.ldy_i(0)
    a.label("nt_outer")
    a.ldx_i(0)
    a.label("nt_inner")
    a.lda_ax_label("pat_data")
    a.sta_a(0x2007)
    a.inx()
    a.cpx_i(64)
    a.bne("nt_inner")
    a.iny()
    a.cpy_i(16)
    a.bne("nt_outer")

    # 精灵位置变量（零页）
    a.lda_i(40).sta_z(0x30)
    a.lda_i(120).sta_z(0x31)

    # APU：Pulse1 持续发声（50% 方波、恒定音量 15）
    a.lda_i(0x01).sta_a(0x4015)
    a.lda_i(0xBF).sta_a(0x4000)
    a.lda_i(0x08).sta_a(0x4001)
    a.lda_i(0x80).sta_a(0x4002)
    a.lda_i(0x01).sta_a(0x4003)

    # 开启 NMI 与渲染
    a.lda_i(0x80).sta_a(0x2000)
    a.lda_i(0x1E).sta_a(0x2001)

    a.label("forever")
    a.jmp_l("forever")

    # ---------------- NMI ----------------
    a.label("nmi")
    a.pha().txa().pha().tya().pha()

    a.lda_i(0x00).sta_a(0x2003)
    a.lda_i(0x02).sta_a(0x4014)        # OAM DMA

    # 读手柄（$4016 串行顺序：A B Select Start Up Down Left Right）
    a.lda_i(1).sta_a(0x4016)
    a.lda_i(0).sta_a(0x4016)
    a.ldx_i(0)
    a.label("pad_loop")
    a.lda_a(0x4016)
    a.and_i(0x01)
    a.sta_zx(0x10)
    a.inx()
    a.cpx_i(8)
    a.bne("pad_loop")

    # 方向键移动精灵
    a.lda_z(0x16).beq("chk_right")
    a.dec_z(0x30)
    a.label("chk_right")
    a.lda_z(0x17).beq("chk_up")
    a.inc_z(0x30)
    a.label("chk_up")
    a.lda_z(0x14).beq("chk_down")
    a.dec_z(0x31)
    a.label("chk_down")
    a.lda_z(0x15).beq("apply_pos")
    a.inc_z(0x31)

    a.label("apply_pos")
    a.lda_z(0x30).sta_a(0x0203)
    a.lda_z(0x30).clc().adc_i(24).sta_a(0x0207)
    a.lda_z(0x30).clc().adc_i(48).sta_a(0x020B)
    a.lda_z(0x30).clc().adc_i(72).sta_a(0x020F)

    a.lda_z(0x31).sta_a(0x0200)
    a.lda_z(0x31).clc().adc_i(12).sta_a(0x0204)
    a.lda_z(0x31).sec().sbc_i(12).sta_a(0x0208)
    a.lda_z(0x31).clc().adc_i(4).sta_a(0x020C)

    # 按住 A 键 → 音调升高
    a.lda_z(0x10).and_i(0x01).beq("tone_low")
    a.lda_i(0x40).sta_a(0x4002)
    a.jmp_l("tone_done")
    a.label("tone_low")
    a.lda_i(0x80).sta_a(0x4002)
    a.label("tone_done")

    # 复位滚动
    a.bit_a(0x2002)
    a.lda_i(0).sta_a(0x2005).sta_a(0x2005)
    a.lda_i(0x80).sta_a(0x2000)

    a.pla().tay().pla().tax().pla()
    a.rti()

    # ---------------- 数据（紧随代码之后） ----------------
    pal_data = bytes([
        0x0F, 0x16, 0x27, 0x30,
        0x0F, 0x12, 0x22, 0x30,
        0x0F, 0x1A, 0x2A, 0x30,
        0x0F, 0x14, 0x24, 0x30,
        0x0F, 0x11, 0x21, 0x30,
        0x0F, 0x16, 0x26, 0x30,
        0x0F, 0x1A, 0x2A, 0x30,
        0x0F, 0x14, 0x24, 0x30,
    ])
    pat_data = bytes(1 + (((i % 32) // 4 + (i // 32)) % 3) for i in range(64))
    spr_data = bytes([
        120, 4, 0, 40,
        132, 4, 1, 64,
        108, 4, 2, 88,
        124, 4, 3, 112,
    ])

    # 记录数据标号（按代码结束位置依次排布）
    data_offset = len(a.code)
    a.labels["pal_data"] = BASE + data_offset
    data_offset += len(pal_data)
    a.labels["pat_data"] = BASE + data_offset
    data_offset += len(pat_data)
    a.labels["spr_data"] = BASE + data_offset
    data_offset += len(spr_data)

    code = a.resolve()
    assert len(code) == data_offset - len(pal_data) - len(pat_data) - len(spr_data)

    prg = bytearray([0xEA] * 0x8000)
    prg[0:len(code)] = code
    pos = len(code)
    for blob in (pal_data, pat_data, spr_data):
        prg[pos:pos + len(blob)] = blob
        pos += len(blob)

    def set_vec(addr, value):
        prg[addr - BASE] = value & 0xFF
        prg[addr - BASE + 1] = (value >> 8) & 0xFF

    set_vec(0xFFFA, a.labels["nmi"])
    set_vec(0xFFFC, a.labels["reset"])
    set_vec(0xFFFE, a.labels["nmi"])

    chr_data = bytearray(8192)
    for t in range(1, 4):
        for row in range(8):
            chr_data[t * 16 + row] = 0xFF  # 实心颜色 t
    ball = [0x18, 0x3C, 0x7E, 0xFF, 0xFF, 0x7E, 0x3C, 0x18]
    for row, v in enumerate(ball):
        chr_data[4 * 16 + row] = v

    return prg, bytes(chr_data)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join("target", "demo.nes")
    prg, chr_data = build_program()
    header = bytearray(b"NES\x1a")
    header.append(2)              # 2 × 16KB PRG = 32KB
    header.append(1)              # 1 × 8KB CHR
    header.extend([0x00, 0x00])   # mapper 0，水平镜像，无电池
    header.extend([0] * 8)
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "wb") as f:
        f.write(header)
        f.write(prg)
        f.write(chr_data)
    print("已生成", out, len(header) + len(prg) + len(chr_data), "字节")


if __name__ == "__main__":
    main()
