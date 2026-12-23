//! 测试公共工具：极简 6502 汇编器（仅覆盖测试用到的指令）与 iNES 构建器。
#![allow(dead_code)]

use std::collections::HashMap;

#[derive(Clone, Copy)]
enum FixupKind {
    Abs,
    Branch,
}

pub struct Asm {
    base: u16,
    pub code: Vec<u8>,
    labels: HashMap<String, u16>,
    fixups: Vec<(usize, FixupKind, String)>,
}

impl Asm {
    pub fn new(base: u16) -> Self {
        Self { base, code: Vec::new(), labels: HashMap::new(), fixups: Vec::new() }
    }

    pub fn pc(&self) -> u16 {
        self.base + self.code.len() as u16
    }

    pub fn label(&mut self, name: &str) -> &mut Self {
        self.labels.insert(name.to_string(), self.pc());
        self
    }

    pub fn emit(&mut self, bytes: &[u8]) -> &mut Self {
        self.code.extend_from_slice(bytes);
        self
    }

    fn imp(&mut self, op: u8) -> &mut Self {
        self.code.push(op);
        self
    }

    fn imm(&mut self, op: u8, v: u8) -> &mut Self {
        self.code.extend_from_slice(&[op, v]);
        self
    }

    fn zp(&mut self, op: u8, a: u8) -> &mut Self {
        self.code.extend_from_slice(&[op, a]);
        self
    }

    fn abs(&mut self, op: u8, a: u16) -> &mut Self {
        self.code.extend_from_slice(&[op, a as u8, (a >> 8) as u8]);
        self
    }

    fn abs_label(&mut self, op: u8, label: &str) -> &mut Self {
        let pos = self.code.len();
        self.code.extend_from_slice(&[op, 0, 0]);
        self.fixups.push((pos + 1, FixupKind::Abs, label.to_string()));
        self
    }

    fn br(&mut self, op: u8, label: &str) -> &mut Self {
        let pos = self.code.len();
        self.code.extend_from_slice(&[op, 0]);
        self.fixups.push((pos + 1, FixupKind::Branch, label.to_string()));
        self
    }

    /// 解析标号，返回 (机器码, 标号表)。
    pub fn finish(&self) -> (Vec<u8>, HashMap<String, u16>) {
        let mut code = self.code.clone();
        for (pos, kind, label) in &self.fixups {
            let target = *self.labels.get(label).unwrap_or_else(|| panic!("未定义标号 {label}"));
            match kind {
                FixupKind::Abs => {
                    code[*pos] = target as u8;
                    code[*pos + 1] = (target >> 8) as u8;
                }
                FixupKind::Branch => {
                    let next = self.base + (*pos as u16) + 1;
                    let off = target as i32 - next as i32;
                    assert!((-128..=127).contains(&off), "分支 {label} 超出范围: {off}");
                    code[*pos] = off as i8 as u8;
                }
            }
        }
        (code, self.labels.clone())
    }

    // 隐含寻址
    pub fn sei(&mut self) -> &mut Self { self.imp(0x78) }
    pub fn cli(&mut self) -> &mut Self { self.imp(0x58) }
    pub fn cld(&mut self) -> &mut Self { self.imp(0xD8) }
    pub fn clc(&mut self) -> &mut Self { self.imp(0x18) }
    pub fn sec(&mut self) -> &mut Self { self.imp(0x38) }
    pub fn nop(&mut self) -> &mut Self { self.imp(0xEA) }
    pub fn txs(&mut self) -> &mut Self { self.imp(0x9A) }
    pub fn inx(&mut self) -> &mut Self { self.imp(0xE8) }
    pub fn dex(&mut self) -> &mut Self { self.imp(0xCA) }
    pub fn iny(&mut self) -> &mut Self { self.imp(0xC8) }
    pub fn dey(&mut self) -> &mut Self { self.imp(0x88) }
    pub fn tax(&mut self) -> &mut Self { self.imp(0xAA) }
    pub fn txa(&mut self) -> &mut Self { self.imp(0x8A) }
    pub fn tay(&mut self) -> &mut Self { self.imp(0xA8) }
    pub fn tya(&mut self) -> &mut Self { self.imp(0x98) }
    pub fn pha(&mut self) -> &mut Self { self.imp(0x48) }
    pub fn pla(&mut self) -> &mut Self { self.imp(0x68) }
    pub fn rts(&mut self) -> &mut Self { self.imp(0x60) }
    pub fn rti(&mut self) -> &mut Self { self.imp(0x40) }
    pub fn asl_a(&mut self) -> &mut Self { self.imp(0x0A) }
    pub fn lsr_a(&mut self) -> &mut Self { self.imp(0x4A) }

    // 立即数
    pub fn lda_imm(&mut self, v: u8) -> &mut Self { self.imm(0xA9, v) }
    pub fn ldx_imm(&mut self, v: u8) -> &mut Self { self.imm(0xA2, v) }
    pub fn ldy_imm(&mut self, v: u8) -> &mut Self { self.imm(0xA0, v) }
    pub fn adc_imm(&mut self, v: u8) -> &mut Self { self.imm(0x69, v) }
    pub fn sbc_imm(&mut self, v: u8) -> &mut Self { self.imm(0xE9, v) }
    pub fn and_imm(&mut self, v: u8) -> &mut Self { self.imm(0x29, v) }
    pub fn ora_imm(&mut self, v: u8) -> &mut Self { self.imm(0x09, v) }
    pub fn eor_imm(&mut self, v: u8) -> &mut Self { self.imm(0x49, v) }
    pub fn cmp_imm(&mut self, v: u8) -> &mut Self { self.imm(0xC9, v) }
    pub fn cpx_imm(&mut self, v: u8) -> &mut Self { self.imm(0xE0, v) }
    pub fn cpy_imm(&mut self, v: u8) -> &mut Self { self.imm(0xC0, v) }
    pub fn lda_indx(&mut self, zp: u8) -> &mut Self { self.zp(0xA1, zp) }
    pub fn sta_indx(&mut self, zp: u8) -> &mut Self { self.zp(0x81, zp) }
    pub fn lda_indy(&mut self, zp: u8) -> &mut Self { self.zp(0xB1, zp) }
    pub fn sta_indy(&mut self, zp: u8) -> &mut Self { self.zp(0x91, zp) }

    // 零页
    pub fn lda_zp(&mut self, a: u8) -> &mut Self { self.zp(0xA5, a) }
    pub fn sta_zp(&mut self, a: u8) -> &mut Self { self.zp(0x85, a) }
    pub fn stx_zp(&mut self, a: u8) -> &mut Self { self.zp(0x86, a) }
    pub fn ldx_zp(&mut self, a: u8) -> &mut Self { self.zp(0xA6, a) }
    pub fn ldy_zp(&mut self, a: u8) -> &mut Self { self.zp(0xA4, a) }
    pub fn inc_zp(&mut self, a: u8) -> &mut Self { self.zp(0xE6, a) }
    pub fn dec_zp(&mut self, a: u8) -> &mut Self { self.zp(0xC6, a) }
    pub fn adc_zp(&mut self, a: u8) -> &mut Self { self.zp(0x65, a) }
    pub fn lda_zpx(&mut self, a: u8) -> &mut Self { self.zp(0xB5, a) }
    pub fn sta_zpx(&mut self, a: u8) -> &mut Self { self.zp(0x95, a) }
    pub fn stx_zpy(&mut self, a: u8) -> &mut Self { self.zp(0x96, a) }

    // 绝对地址
    pub fn lda_abs(&mut self, a: u16) -> &mut Self { self.abs(0xAD, a) }
    pub fn sta_abs(&mut self, a: u16) -> &mut Self { self.abs(0x8D, a) }
    pub fn stx_abs(&mut self, a: u16) -> &mut Self { self.abs(0x8E, a) }
    pub fn sty_abs(&mut self, a: u16) -> &mut Self { self.abs(0x8C, a) }
    pub fn inc_abs(&mut self, a: u16) -> &mut Self { self.abs(0xEE, a) }
    pub fn bit_abs(&mut self, a: u16) -> &mut Self { self.abs(0x2C, a) }
    pub fn lda_absx(&mut self, a: u16) -> &mut Self { self.abs(0xBD, a) }
    pub fn lda_absy(&mut self, a: u16) -> &mut Self { self.abs(0xB9, a) }
    pub fn sta_absx(&mut self, a: u16) -> &mut Self { self.abs(0x9D, a) }
    pub fn sta_absy(&mut self, a: u16) -> &mut Self { self.abs(0x99, a) }
    pub fn jmp(&mut self, a: u16) -> &mut Self { self.abs(0x4C, a) }
    pub fn jmp_ind(&mut self, a: u16) -> &mut Self { self.abs(0x6C, a) }
    pub fn jsr(&mut self, a: u16) -> &mut Self { self.abs(0x20, a) }

    // 标号引用
    pub fn jmp_l(&mut self, label: &str) -> &mut Self { self.abs_label(0x4C, label) }
    pub fn jsr_l(&mut self, label: &str) -> &mut Self { self.abs_label(0x20, label) }

    // 分支
    pub fn bpl(&mut self, label: &str) -> &mut Self { self.br(0x10, label) }
    pub fn bmi(&mut self, label: &str) -> &mut Self { self.br(0x30, label) }
    pub fn bvc(&mut self, label: &str) -> &mut Self { self.br(0x50, label) }
    pub fn bvs(&mut self, label: &str) -> &mut Self { self.br(0x70, label) }
    pub fn bcc(&mut self, label: &str) -> &mut Self { self.br(0x90, label) }
    pub fn bcs(&mut self, label: &str) -> &mut Self { self.br(0xB0, label) }
    pub fn bne(&mut self, label: &str) -> &mut Self { self.br(0xD0, label) }
    pub fn beq(&mut self, label: &str) -> &mut Self { self.br(0xF0, label) }
}

/// 构建 iNES 文件头 + PRG + CHR。`flags6` 的 bit0=垂直镜像、bit1=电池存档、bit3=四屏。
pub fn make_ines(prg: &[u8], chr: &[u8], mapper: u16, flags6_extra: u8) -> Vec<u8> {
    assert!(prg.len() % 16384 == 0);
    assert!(chr.len() % 8192 == 0);
    let mut v = Vec::with_capacity(16 + prg.len() + chr.len());
    v.extend_from_slice(b"NES\x1a");
    v.push((prg.len() / 16384) as u8);
    v.push((chr.len() / 8192) as u8);
    v.push((((mapper as u8) & 0x0F) << 4) | (flags6_extra & 0x0F));
    v.push((mapper & 0xF0) as u8);
    v.extend_from_slice(&[0u8; 8]);
    v.extend_from_slice(prg);
    v.extend_from_slice(chr);
    v
}

/// 把 `code` 放到 32KB PRG 的起始处，并在 $FFFA-$FFFF 写入 NMI / RESET / IRQ 向量。
pub fn prg_from_code(code: &[u8], nmi: u16, reset: u16, irq: u16) -> Vec<u8> {
    let mut prg = vec![0xEAu8; 0x8000];
    assert!(code.len() <= 0x7FFA, "测试程序过长");
    prg[..code.len()].copy_from_slice(code);
    prg[0x7FFA] = nmi as u8;
    prg[0x7FFB] = (nmi >> 8) as u8;
    prg[0x7FFC] = reset as u8;
    prg[0x7FFD] = (reset >> 8) as u8;
    prg[0x7FFE] = irq as u8;
    prg[0x7FFF] = (irq >> 8) as u8;
    prg
}

/// 生成 8KB CHR：tile 1 实心色 1，tile 2 实心色 2，tile 3 实心色 3，tile 4 实心色 1（精灵用）。
pub fn basic_chr() -> Vec<u8> {
    let mut chr = vec![0u8; 8192];
    // tile n 的图案表从 n*16 开始，前 8 字节为低位平面，后 8 字节为高位平面
    for row in 0..8 {
        chr[1 * 16 + row] = 0xFF;
        chr[2 * 16 + 8 + row] = 0xFF;
        chr[3 * 16 + row] = 0xFF;
        chr[3 * 16 + 8 + row] = 0xFF;
        chr[4 * 16 + row] = 0xFF;
    }
    chr
}
