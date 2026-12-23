//! 2A03 的 CPU 部分：MOS 6502（不含十进制模式）。
//!
//! 实现全部 151 条官方指令以及常见的非官方指令（LAX/SAX/DCP/ISC/SLO/RLA/SRE/RRA/ANC/ALR/ARR/SBX 等）。
//! 时序为指令级：每条指令返回其占用的 CPU 周期数（含跨页、分支惩罚），由外层逐周期驱动 PPU/APU。

mod exec;

use crate::bus::Bus;

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_D: u8 = 0x08;
pub const FLAG_B: u8 = 0x10;
pub const FLAG_U: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

#[derive(Debug, Clone)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    /// 状态寄存器：bit5 恒为 1，bit4(B) 在内部恒为 0，仅在压栈时置位。
    pub p: u8,
    /// 已执行的 CPU 周期总数（调试 / 测试用）。
    pub total_cycles: u64,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self { a: 0, x: 0, y: 0, sp: 0xFD, pc: 0, p: 0x24, total_cycles: 0 }
    }

    /// 上电 / 复位：从 $FFFC 取复位向量。
    pub fn reset(&mut self, bus: &mut impl Bus) -> u32 {
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xFD;
        self.p = 0x24;
        let lo = bus.read(0xFFFC) as u16;
        let hi = bus.read(0xFFFD) as u16;
        self.pc = lo | (hi << 8);
        self.total_cycles = self.total_cycles.wrapping_add(7);
        7
    }

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u8, cond: bool) {
        if cond {
            self.p |= f;
        } else {
            self.p &= !f;
        }
    }

    #[inline]
    fn set_zn(&mut self, v: u8) {
        self.p = (self.p & !(FLAG_N | FLAG_Z)) | (v & 0x80) | if v == 0 { FLAG_Z } else { 0 };
    }

    #[inline]
    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn fetch16(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.fetch(bus) as u16;
        let hi = self.fetch(bus) as u16;
        lo | (hi << 8)
    }

    fn push(&mut self, bus: &mut impl Bus, v: u8) {
        bus.write(0x0100 | self.sp as u16, v);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x0100 | self.sp as u16)
    }

    // ----- 寻址辅助 -----

    #[inline]
    fn zp(&mut self, bus: &mut impl Bus) -> u16 {
        self.fetch(bus) as u16
    }

    #[inline]
    fn zp_x(&mut self, bus: &mut impl Bus) -> u16 {
        self.fetch(bus).wrapping_add(self.x) as u16
    }

    #[inline]
    fn zp_y(&mut self, bus: &mut impl Bus) -> u16 {
        self.fetch(bus).wrapping_add(self.y) as u16
    }

    #[inline]
    fn abs(&mut self, bus: &mut impl Bus) -> u16 {
        self.fetch16(bus)
    }

    #[inline]
    fn abs_x(&mut self, bus: &mut impl Bus) -> (u16, bool) {
        let base = self.fetch16(bus);
        let addr = base.wrapping_add(self.x as u16);
        (addr, (base & 0xFF00) != (addr & 0xFF00))
    }

    #[inline]
    fn abs_y(&mut self, bus: &mut impl Bus) -> (u16, bool) {
        let base = self.fetch16(bus);
        let addr = base.wrapping_add(self.y as u16);
        (addr, (base & 0xFF00) != (addr & 0xFF00))
    }

    /// (zp,X)：零页指针加法回绕。
    #[inline]
    fn ind_x(&mut self, bus: &mut impl Bus) -> u16 {
        let ptr = self.fetch(bus).wrapping_add(self.x);
        let lo = bus.read(ptr as u16) as u16;
        let hi = bus.read(ptr.wrapping_add(1) as u16) as u16;
        lo | (hi << 8)
    }

    /// (zp),Y：零页指针高位回绕，结果可跨页。
    #[inline]
    fn ind_y(&mut self, bus: &mut impl Bus) -> (u16, bool) {
        let ptr = self.fetch(bus);
        let lo = bus.read(ptr as u16) as u16;
        let hi = bus.read(ptr.wrapping_add(1) as u16) as u16;
        let base = lo | (hi << 8);
        let addr = base.wrapping_add(self.y as u16);
        (addr, (base & 0xFF00) != (addr & 0xFF00))
    }

    // ----- ALU 辅助 -----

    #[inline]
    fn adc(&mut self, v: u8) {
        let a = self.a as u16;
        let b = v as u16;
        let c = (self.p & FLAG_C) as u16;
        let sum = a + b + c;
        self.set_flag(FLAG_C, sum > 0xFF);
        self.set_flag(FLAG_V, (!(a ^ b) & (a ^ sum) & 0x80) != 0);
        self.a = sum as u8;
        self.set_zn(self.a);
    }

    #[inline]
    fn sbc(&mut self, v: u8) {
        // A - v - (1 - C) == A + !v + C
        self.adc(!v);
    }

    #[inline]
    fn cmp(&mut self, reg: u8, v: u8) {
        let r = reg.wrapping_sub(v);
        self.set_flag(FLAG_C, reg >= v);
        self.set_zn(r);
    }

    #[inline]
    fn bit(&mut self, v: u8) {
        self.set_flag(FLAG_Z, self.a & v == 0);
        self.set_flag(FLAG_N, v & 0x80 != 0);
        self.set_flag(FLAG_V, v & 0x40 != 0);
    }

    #[inline]
    fn ora(&mut self, v: u8) {
        self.a |= v;
        self.set_zn(self.a);
    }

    #[inline]
    fn and(&mut self, v: u8) {
        self.a &= v;
        self.set_zn(self.a);
    }

    #[inline]
    fn eor(&mut self, v: u8) {
        self.a ^= v;
        self.set_zn(self.a);
    }

    #[inline]
    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = v << 1;
        self.set_zn(r);
        r
    }

    #[inline]
    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x01 != 0);
        let r = v >> 1;
        self.set_zn(r);
        r
    }

    #[inline]
    fn rol(&mut self, v: u8) -> u8 {
        let c = (self.p & FLAG_C) as u8;
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = (v << 1) | c;
        self.set_zn(r);
        r
    }

    #[inline]
    fn ror(&mut self, v: u8) -> u8 {
        let c = (self.p & FLAG_C) << 7;
        self.set_flag(FLAG_C, v & 0x01 != 0);
        let r = (v >> 1) | c;
        self.set_zn(r);
        r
    }

    #[inline]
    fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.set_zn(r);
        r
    }

    #[inline]
    fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.set_zn(r);
        r
    }

    fn branch(&mut self, bus: &mut impl Bus, cond: bool) -> u32 {
        let off = self.fetch(bus) as i8;
        if !cond {
            return 2;
        }
        let old = self.pc;
        let new = old.wrapping_add(off as u16);
        self.pc = new;
        if (old & 0xFF00) != (new & 0xFF00) {
            4
        } else {
            3
        }
    }

    /// 中断 / BRK 压栈并跳转。调用时 `self.pc` 已经指向要压栈的返回地址。
    fn service_interrupt(&mut self, bus: &mut impl Bus, vector: u16, brk: bool) -> u32 {
        self.push(bus, (self.pc >> 8) as u8);
        self.push(bus, self.pc as u8);
        let flags = if brk { self.p | FLAG_B | FLAG_U } else { (self.p | FLAG_U) & !FLAG_B };
        self.push(bus, flags);
        self.p |= FLAG_I;
        let lo = bus.read(vector) as u16;
        let hi = bus.read(vector + 1) as u16;
        self.pc = lo | (hi << 8);
        7
    }

    /// 执行一条指令（含处理挂起的中断），返回消耗的 CPU 周期数。
    pub fn step(&mut self, bus: &mut impl Bus) -> u32 {
        let cycles = if bus.take_nmi() {
            self.service_interrupt(bus, 0xFFFA, false)
        } else if !self.flag(FLAG_I) && bus.irq_line() {
            self.service_interrupt(bus, 0xFFFE, false)
        } else {
            let opcode = self.fetch(bus);
            self.exec(opcode, bus)
        };
        self.total_cycles = self.total_cycles.wrapping_add(cycles as u64);
        cycles
    }
}
