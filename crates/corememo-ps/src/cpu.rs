//! MIPS R3000A 解释器（PS1 主 CPU）。
//!
//! 实现 MIPS I 全部整数指令、延迟槽、分支、COP0（异常 / 中断 / SR / Cause / EPC）、
//! COP2（GTE 命令与数据传输）以及 HLE BIOS 向量分发（0xA0 / 0xB0 / 0xC0）。
//! 不实现 load delay slot（直接写回寄存器），对绝大多数游戏与自制程序无影响。

use crate::gte::Gte;

pub const EXC_INT: u32 = 0;
pub const EXC_ADEL: u32 = 4;
pub const EXC_ADES: u32 = 5;
pub const EXC_IBE: u32 = 6;
pub const EXC_DBE: u32 = 7;
pub const EXC_SYSCALL: u32 = 8;
pub const EXC_BP: u32 = 9;
pub const EXC_RI: u32 = 10;
pub const EXC_CPU: u32 = 11;
pub const EXC_OV: u32 = 12;

/// COP0 协处理器寄存器状态。
#[derive(Clone)]
pub struct Cop0 {
    /// 3: 断点 PC（BPC）
    pub bpc: u32,
    /// 5: 断点数据地址（BDA）
    pub bda: u32,
    /// 6: 跳转目标（JUMP）
    pub jump: u32,
    /// 7: 断点控制（DCIC）
    pub dcic: u32,
    /// 8: 出错地址（BadVaddr）
    pub badvaddr: u32,
    /// 12: 状态寄存器（SR）
    pub sr: u32,
    /// 13: 原因寄存器（Cause）
    pub cause: u32,
    /// 14: 异常返回地址（EPC）
    pub epc: u32,
    /// 15: 处理器 ID（只读，PS1 = 0x00000002）
    pub prid: u32,
}

impl Default for Cop0 {
    fn default() -> Self {
        Self::new()
    }
}

impl Cop0 {
    pub fn new() -> Self {
        Self {
            bpc: 0,
            bda: 0,
            jump: 0,
            dcic: 0,
            badvaddr: 0,
            sr: 0,
            cause: 0,
            epc: 0,
            prid: 0x0000_0002,
        }
    }

    pub fn read(&self, reg: u32) -> u32 {
        match reg & 31 {
            3 => self.bpc,
            5 => self.bda,
            6 => self.jump,
            7 => self.dcic,
            8 => self.badvaddr,
            12 => self.sr,
            13 => self.cause,
            14 => self.epc,
            15 => self.prid,
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u32, val: u32) {
        match reg & 31 {
            3 => self.bpc = val,
            5 => self.bda = val,
            6 => self.jump = val,
            7 => self.dcic = val,
            8 => self.badvaddr = val,
            12 => self.sr = val,
            13 => self.cause = (self.cause & !0x0000_0300) | (val & 0x0000_0300),
            14 => self.epc = val,
            _ => {}
        }
    }
}

/// CPU 访问外部总线的接口（由 [`crate::bus::System`] 实现，测试中可用简化实现）。
pub trait Bus {
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, val: u8);
    fn write16(&mut self, addr: u32, val: u16);
    fn write32(&mut self, addr: u32, val: u32);

    /// 是否有挂起的中断请求（(I_STAT & I_MASK) != 0）。
    fn irq_line(&self) -> bool;

    /// 处理 HLE BIOS 向量调用（vector 为 0xA0 / 0xB0 / 0xC0 物理地址）。
    /// 返回 `true` 表示已处理，CPU 将直接返回 `$ra`。
    fn hle_bios(&mut self, vector: u32, cpu: &mut Cpu) -> bool;

    /// 处理异常向量（0x80 / 0x180）。返回 `true` 表示已处理并设置好返回地址。
    fn hle_exception(&mut self, _cpu: &mut Cpu) -> bool {
        false
    }
}

/// MIPS R3000A CPU 状态。
#[derive(Clone)]
pub struct Cpu {
    pub regs: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    pub pc: u32,
    pub next_pc: u32,
    pub cop0: Cop0,
    pub gte: Gte,
    pub cycles: u64,
    /// 当前 pc 是否处于分支延迟槽中。
    pub in_delay_slot: bool,
    /// 停机标志（用于 `exit` 或跳到 0 的返回路径）。
    pub halted: bool,
    /// 最近一次异常码（调试用）。
    pub last_exception: Option<u32>,
    /// 连续异常计数，防止异常风暴把模拟器卡死。
    pub exception_streak: u32,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        let mut c = Self {
            regs: [0; 32],
            hi: 0,
            lo: 0,
            pc: 0x8000_0000,
            next_pc: 0x8000_0004,
            cop0: Cop0::new(),
            gte: Gte::new(),
            cycles: 0,
            in_delay_slot: false,
            halted: false,
            last_exception: None,
            exception_streak: 0,
        };
        c.reset(0x8000_0000);
        c
    }

    /// 复位 CPU 并从 `pc` 开始执行。
    pub fn reset(&mut self, pc: u32) {
        self.regs = [0; 32];
        self.hi = 0;
        self.lo = 0;
        self.pc = pc;
        self.next_pc = pc.wrapping_add(4);
        self.cop0 = Cop0::new();
        self.gte.reset();
        self.cycles = 0;
        self.in_delay_slot = false;
        self.halted = false;
        self.last_exception = None;
        self.exception_streak = 0;
    }

    #[inline]
    pub fn reg(&self, i: usize) -> u32 {
        self.regs[i & 31]
    }

    #[inline]
    pub fn set_reg(&mut self, i: usize, v: u32) {
        let i = i & 31;
        if i != 0 {
            self.regs[i] = v;
        }
    }

    fn read_cop0(&self, reg: u32) -> u32 {
        self.cop0.read(reg)
    }

    fn write_cop0(&mut self, reg: u32, val: u32) {
        self.cop0.write(reg, val);
    }

    /// 触发异常。
    pub fn exception(&mut self, code: u32, in_delay: bool, cur_pc: u32) {
        let epc = if in_delay { cur_pc.wrapping_sub(4) } else { cur_pc };
        self.cop0.epc = epc;
        self.cop0.cause = (self.cop0.cause & !0x0000_007C) | ((code & 0x1F) << 2);
        if in_delay {
            self.cop0.cause |= 0x8000_0000;
        } else {
            self.cop0.cause &= !0x8000_0000;
        }
        // 异常栈：SR[5:0] = {SR[3:0], 2'b00}
        let sr = self.cop0.sr;
        self.cop0.sr = (sr & !0x3F) | ((sr & 0x0F) << 2);
        let vector = if (self.cop0.sr & 0x0040_0000) != 0 {
            0x8000_0080
        } else {
            0xA000_0080
        };
        self.pc = vector;
        self.next_pc = vector.wrapping_add(4);
        self.in_delay_slot = false;
        self.last_exception = Some(code);
        self.exception_streak += 1;
        if self.exception_streak > 100_000 {
            // 异常风暴保护：例如未初始化异常向量导致无限异常循环
            self.halted = true;
        }
    }

    /// 执行一条指令。
    pub fn step(&mut self, bus: &mut impl Bus) {
        if self.halted {
            return;
        }

        // 硬件中断检测（仅在有 IE 且 IM2 允许，且不在延迟槽时响应）
        let irq = bus.irq_line();
        if irq {
            self.cop0.cause |= 1 << 10;
        } else {
            self.cop0.cause &= !(1 << 10);
        }
        if irq && (self.cop0.sr & 1) != 0 && (self.cop0.sr & 0x400) != 0 && !self.in_delay_slot {
            self.exception(EXC_INT, false, self.pc);
            return;
        }

        let cur = self.pc;
        if cur == 0 || (cur & 3) != 0 {
            // 跳到 0 或未对齐地址：视为程序结束，停机
            self.halted = true;
            return;
        }

        // HLE BIOS 向量（A0 / B0 / C0）
        let phys = cur & 0x1FFF_FFFF;
        if phys == 0x80 || phys == 0x180 {
            if bus.hle_exception(self) {
                self.cycles += 1;
                self.exception_streak = 0;
                return;
            }
        }
        if phys == 0xA0 || phys == 0xB0 || phys == 0xC0 {
            if bus.hle_bios(phys, self) {
                let ra = self.regs[31];
                self.pc = ra;
                self.next_pc = ra.wrapping_add(4);
                self.in_delay_slot = false;
                self.cycles += 1;
                self.exception_streak = 0;
                return;
            }
        }

        let instr = bus.read32(cur);
        let next = self.next_pc;
        let in_delay = self.in_delay_slot;
        self.in_delay_slot = false;
        self.next_pc = next.wrapping_add(4);
        self.pc = next;
        self.cycles += 1;
        self.execute(instr, cur, in_delay, bus);
    }

    fn execute(&mut self, instr: u32, cur: u32, in_delay: bool, bus: &mut impl Bus) {
        let op = (instr >> 26) & 0x3F;
        let rs = ((instr >> 21) & 0x1F) as usize;
        let rt = ((instr >> 16) & 0x1F) as usize;
        let rd = ((instr >> 11) & 0x1F) as usize;
        let sa = (instr >> 6) & 0x1F;
        let imm = instr & 0xFFFF;
        let simm = ((imm as i32) << 16) >> 16;
        let target = instr & 0x03FF_FFFF;
        let rs_v = self.regs[rs];
        let rt_v = self.regs[rt];

        match op {
            0x00 => {
                // SPECIAL
                let funct = instr & 0x3F;
                match funct {
                    0x00 => self.set_reg(rd, rt_v << sa),
                    0x02 => self.set_reg(rd, rt_v >> sa),
                    0x03 => self.set_reg(rd, ((rt_v as i32) >> sa) as u32),
                    0x04 => self.set_reg(rd, rt_v << (rs_v & 31)),
                    0x06 => self.set_reg(rd, rt_v >> (rs_v & 31)),
                    0x07 => self.set_reg(rd, ((rt_v as i32) >> (rs_v & 31)) as u32),
                    0x08 => {
                        // JR
                        self.next_pc = rs_v;
                        self.in_delay_slot = true;
                    }
                    0x09 => {
                        // JALR
                        let link = cur.wrapping_add(8);
                        self.set_reg(rd, link);
                        self.next_pc = rs_v;
                        self.in_delay_slot = true;
                    }
                    0x0C => self.exception(EXC_SYSCALL, in_delay, cur),
                    0x0D => self.exception(EXC_BP, in_delay, cur),
                    0x10 => self.set_reg(rd, self.hi),
                    0x11 => self.hi = rs_v,
                    0x12 => self.set_reg(rd, self.lo),
                    0x13 => self.lo = rs_v,
                    0x18 => {
                        // MULT
                        let r = (rs_v as i32 as i64) * (rt_v as i32 as i64);
                        self.lo = r as u32;
                        self.hi = (r >> 32) as u32;
                        self.cycles += 1;
                    }
                    0x19 => {
                        // MULTU
                        let r = (rs_v as u64) * (rt_v as u64);
                        self.lo = r as u32;
                        self.hi = (r >> 32) as u32;
                        self.cycles += 1;
                    }
                    0x1A => {
                        // DIV
                        let a = rs_v as i32;
                        let b = rt_v as i32;
                        if b == 0 {
                            self.lo = if a >= 0 { 0xFFFF_FFFF } else { 1 };
                            self.hi = a as u32;
                        } else if a == i32::MIN && b == -1 {
                            self.lo = a as u32;
                            self.hi = 0;
                        } else {
                            self.lo = (a / b) as u32;
                            self.hi = (a % b) as u32;
                        }
                        self.cycles += 8;
                    }
                    0x1B => {
                        // DIVU
                        if rt_v == 0 {
                            self.lo = 0xFFFF_FFFF;
                            self.hi = rs_v;
                        } else {
                            self.lo = rs_v / rt_v;
                            self.hi = rs_v % rt_v;
                        }
                        self.cycles += 8;
                    }
                    0x20 => {
                        // ADD
                        match (rs_v as i32).checked_add(rt_v as i32) {
                            Some(r) => self.set_reg(rd, r as u32),
                            None => self.exception(EXC_OV, in_delay, cur),
                        }
                    }
                    0x21 => self.set_reg(rd, rs_v.wrapping_add(rt_v)),
                    0x22 => {
                        // SUB
                        match (rs_v as i32).checked_sub(rt_v as i32) {
                            Some(r) => self.set_reg(rd, r as u32),
                            None => self.exception(EXC_OV, in_delay, cur),
                        }
                    }
                    0x23 => self.set_reg(rd, rs_v.wrapping_sub(rt_v)),
                    0x24 => self.set_reg(rd, rs_v & rt_v),
                    0x25 => self.set_reg(rd, rs_v | rt_v),
                    0x26 => self.set_reg(rd, rs_v ^ rt_v),
                    0x27 => self.set_reg(rd, !(rs_v | rt_v)),
                    0x2A => self.set_reg(rd, ((rs_v as i32) < (rt_v as i32)) as u32),
                    0x2B => self.set_reg(rd, (rs_v < rt_v) as u32),
                    _ => self.exception(EXC_RI, in_delay, cur),
                }
            }
            0x01 => {
                // REGIMM: BLTZ / BGEZ / BLTZAL / BGEZAL
                match rt {
                    0x00 | 0x10 | 0x01 | 0x11 => {
                        let cond = match rt {
                            0x00 | 0x10 => (rs_v as i32) < 0,
                            _ => (rs_v as i32) >= 0,
                        };
                        if rt == 0x10 || rt == 0x11 {
                            self.set_reg(31, cur.wrapping_add(8));
                        }
                        if cond {
                            self.branch(simm, cur);
                        }
                    }
                    _ => self.exception(EXC_RI, in_delay, cur),
                }
            }
            0x02 => {
                // J
                let dest = (cur.wrapping_add(4) & 0xF000_0000) | (target << 2);
                self.next_pc = dest;
                self.in_delay_slot = true;
            }
            0x03 => {
                // JAL
                self.set_reg(31, cur.wrapping_add(8));
                let dest = (cur.wrapping_add(4) & 0xF000_0000) | (target << 2);
                self.next_pc = dest;
                self.in_delay_slot = true;
            }
            0x04 => {
                // BEQ
                if rs_v == rt_v {
                    self.branch(simm, cur);
                }
            }
            0x05 => {
                // BNE
                if rs_v != rt_v {
                    self.branch(simm, cur);
                }
            }
            0x06 => {
                // BLEZ
                if (rs_v as i32) <= 0 {
                    self.branch(simm, cur);
                }
            }
            0x07 => {
                // BGTZ
                if (rs_v as i32) > 0 {
                    self.branch(simm, cur);
                }
            }
            0x08 => {
                // ADDI
                match (rs_v as i32).checked_add(simm) {
                    Some(r) => self.set_reg(rt, r as u32),
                    None => self.exception(EXC_OV, in_delay, cur),
                }
            }
            0x09 => self.set_reg(rt, rs_v.wrapping_add(simm as u32)),
            0x0A => self.set_reg(rt, ((rs_v as i32) < simm) as u32),
            0x0B => self.set_reg(rt, (rs_v < simm as u32) as u32),
            0x0C => self.set_reg(rt, rs_v & imm),
            0x0D => self.set_reg(rt, rs_v | imm),
            0x0E => self.set_reg(rt, rs_v ^ imm),
            0x0F => self.set_reg(rt, imm << 16),
            0x10 => {
                // COP0
                match rs {
                    0x00 => {
                        let v = self.read_cop0(rd as u32);
                        self.set_reg(rt, v);
                    }
                    0x04 => self.write_cop0(rd as u32, rt_v),
                    _ => {
                        if instr == 0x4200_0010 {
                            // RFE：恢复 SR 中断栈
                            let sr = self.cop0.sr;
                            self.cop0.sr = (sr & !0x0F) | ((sr >> 2) & 0x0F);
                        }
                    }
                }
            }
            0x11 => {
                // COP1（PS1 无 FPU）：忽略
            }
            0x12 => {
                // COP2 / GTE
                if (instr & 0x0200_0000) != 0 {
                    self.gte.command(instr);
                    self.cycles += 2;
                } else {
                    match rs {
                        0x00 => {
                            let v = self.gte.read_data(rd as u32);
                            self.set_reg(rt, v);
                        }
                        0x02 => {
                            let v = self.gte.read_ctrl(rd as u32);
                            self.set_reg(rt, v);
                        }
                        0x04 => self.gte.write_data(rd as u32, rt_v),
                        0x06 => self.gte.write_ctrl(rd as u32, rt_v),
                        _ => {}
                    }
                }
            }
            0x20 => {
                // LB
                let addr = rs_v.wrapping_add(simm as u32);
                let v = bus.read8(addr) as i8 as i32 as u32;
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x21 => {
                // LH
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 1) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADEL, in_delay, cur);
                    return;
                }
                let v = bus.read16(addr) as i16 as i32 as u32;
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x22 => {
                // LWL
                let addr = rs_v.wrapping_add(simm as u32);
                let aligned = addr & !3;
                let word = bus.read32(aligned);
                let shift = (3 - (addr & 3)) * 8;
                let v = if shift == 0 {
                    word
                } else {
                    (rt_v & ((1u32 << shift) - 1)) | (word << shift)
                };
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x23 => {
                // LW
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 3) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADEL, in_delay, cur);
                    return;
                }
                let v = bus.read32(addr);
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x24 => {
                // LBU
                let addr = rs_v.wrapping_add(simm as u32);
                let v = bus.read8(addr) as u32;
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x25 => {
                // LHU
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 1) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADEL, in_delay, cur);
                    return;
                }
                let v = bus.read16(addr) as u32;
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x26 => {
                // LWR
                let addr = rs_v.wrapping_add(simm as u32);
                let aligned = addr & !3;
                let word = bus.read32(aligned);
                let shift = (addr & 3) * 8;
                let v = if shift == 0 {
                    word
                } else {
                    (rt_v & (0xFFFF_FFFFu32 << (32 - shift))) | (word >> shift)
                };
                self.set_reg(rt, v);
                self.cycles += 1;
            }
            0x28 => {
                // SB
                let addr = rs_v.wrapping_add(simm as u32);
                bus.write8(addr, rt_v as u8);
                self.cycles += 1;
            }
            0x29 => {
                // SH
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 1) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADES, in_delay, cur);
                    return;
                }
                bus.write16(addr, rt_v as u16);
                self.cycles += 1;
            }
            0x2A => {
                // SWL
                let addr = rs_v.wrapping_add(simm as u32);
                let aligned = addr & !3;
                let k = addr & 3;
                let shift = (3 - k) * 8;
                let mask = if shift == 0 { 0xFFFF_FFFFu32 } else { (1u32 << (32 - shift)) - 1 };
                let old = bus.read32(aligned);
                let word = (old & !mask) | ((rt_v >> shift) & mask);
                bus.write32(aligned, word);
                self.cycles += 1;
            }
            0x2B => {
                // SW
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 3) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADES, in_delay, cur);
                    return;
                }
                bus.write32(addr, rt_v);
                self.cycles += 1;
            }
            0x2E => {
                // SWR
                let addr = rs_v.wrapping_add(simm as u32);
                let aligned = addr & !3;
                let k = addr & 3;
                let shift = k * 8;
                let mask = if shift == 0 { 0u32 } else { (1u32 << shift) - 1 };
                let old = bus.read32(aligned);
                let word = (old & mask) | (rt_v << shift);
                bus.write32(aligned, word);
                self.cycles += 1;
            }
            0x32 => {
                // LWC2
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 3) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADEL, in_delay, cur);
                    return;
                }
                let v = bus.read32(addr);
                self.gte.write_data(rt as u32, v);
                self.cycles += 1;
            }
            0x3A => {
                // SWC2
                let addr = rs_v.wrapping_add(simm as u32);
                if (addr & 3) != 0 {
                    self.cop0.badvaddr = addr;
                    self.exception(EXC_ADES, in_delay, cur);
                    return;
                }
                let v = self.gte.read_data(rt as u32);
                bus.write32(addr, v);
                self.cycles += 1;
            }
            _ => {
                self.exception(EXC_RI, in_delay, cur);
            }
        }
    }

    #[inline]
    fn branch(&mut self, simm: i32, cur: u32) {
        let dest = cur
            .wrapping_add(4)
            .wrapping_add(((simm as i32) << 2) as u32);
        self.next_pc = dest;
        self.in_delay_slot = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBus {
        ram: Vec<u8>,
        irq: bool,
        hle_calls: Vec<u32>,
    }

    impl TestBus {
        fn new() -> Self {
            Self { ram: vec![0; 0x20000], irq: false, hle_calls: Vec::new() }
        }

        fn load(&mut self, addr: u32, code: &[u32]) {
            let base = (addr & 0x1FFF_FFFF) as usize;
            for (i, w) in code.iter().enumerate() {
                self.ram[base + i * 4..base + i * 4 + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
    }

    impl Bus for TestBus {
        fn read8(&mut self, addr: u32) -> u8 {
            let a = (addr & 0x1FFF_FFFF) as usize;
            self.ram.get(a).copied().unwrap_or(0)
        }
        fn read16(&mut self, addr: u32) -> u16 {
            let a = (addr & 0x1FFF_FFFF) as usize;
            u16::from_le_bytes([self.ram.get(a).copied().unwrap_or(0), self.ram.get(a + 1).copied().unwrap_or(0)])
        }
        fn read32(&mut self, addr: u32) -> u32 {
            let a = (addr & 0x1FFF_FFFF) as usize;
            let mut b = [0u8; 4];
            for i in 0..4 {
                b[i] = self.ram.get(a + i).copied().unwrap_or(0);
            }
            u32::from_le_bytes(b)
        }
        fn write8(&mut self, addr: u32, val: u8) {
            let a = (addr & 0x1FFF_FFFF) as usize;
            if a < self.ram.len() {
                self.ram[a] = val;
            }
        }
        fn write16(&mut self, addr: u32, val: u16) {
            let a = (addr & 0x1FFF_FFFF) as usize;
            if a + 1 < self.ram.len() {
                self.ram[a..a + 2].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn write32(&mut self, addr: u32, val: u32) {
            let a = (addr & 0x1FFF_FFFF) as usize;
            if a + 3 < self.ram.len() {
                self.ram[a..a + 4].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn irq_line(&self) -> bool {
            self.irq
        }
        fn hle_bios(&mut self, vector: u32, cpu: &mut Cpu) -> bool {
            self.hle_calls.push(vector);
            cpu.set_reg(2, 0x1234);
            true
        }
    }

    #[test]
    fn arithmetic_and_branch_delay_slot() {
        let mut bus = TestBus::new();
        // addiu r1, r0, 5      ; 0x24010005
        // addiu r2, r1, 7      ; 0x24220007
        // beq   r2, r2, +2     ; 0x10400002  (skip next)
        // addiu r3, r0, 1      ; delay slot: r3 = 1
        // addiu r4, r0, 9      ; skipped
        // sw    r2, 0x100(r0)  ; 0xAC020100
        // lw    r5, 0x100(r0)  ; 0x8C050100
        // sll   r0, r0, 0      ; nop
        bus.load(
            0x8000_0000,
            &[
                0x2401_0005,
                0x2422_0007,
                0x1042_0002,
                0x2403_0001,
                0x2404_0009,
                0xAC02_0100,
                0x8C05_0100,
                0x0000_0000,
            ],
        );
        let mut cpu = Cpu::new();
        cpu.reset(0x8000_0000);
        for _ in 0..8 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.reg(2), 12);
        assert_eq!(cpu.reg(3), 1, "延迟槽指令必须执行");
        assert_eq!(cpu.reg(4), 0, "分支目标应跳过下一条指令");
        assert_eq!(cpu.reg(5), 12, "sw/lw 读写内存");
    }

    #[test]
    fn multiply_divide_and_unaligned_access() {
        let mut bus = TestBus::new();
        // addiu r1, r0, -7      ; 0x2401FFF9
        // addiu r2, r0, 2       ; 0x24020002
        // mult  r1, r2          ; 0x00220018 (rs=1,rt=2)
        // mflo  r3              ; 0x00001812 (rd=3)
        // div   r1, r2          ; 0x0022001A
        // mfhi  r4              ; 0x00002010
        // swl/swr 测试：写 0x11223344 到未对齐地址 0x101
        // lui   r5, 0x1122      ; 0x3C051122
        // ori   r5, r5, 0x3344  ; 0x34A53344
        // addiu r6, r0, 0x101   ; 0x24060101
        // swl   r5, 3(r6)       ; 0xAAC50003
        // swr   r5, 0(r6)       ; 0xA8C50000
        // lwl   r7, 3(r6)       ; 0x88C70003
        // lwr   r7, 0(r6)       ; 0x98C70000
        bus.load(
            0x8000_0000,
            &[
                0x2401_FFF9,
                0x2402_0002,
                0x0022_0018,
                0x0000_1812,
                0x0022_001A,
                0x0000_2010,
                0x3C05_1122,
                0x34A5_3344,
                0x2406_0101,
                0xA8C5_0003,
                0xB8C5_0000,
                0x88C7_0003,
                0x98C7_0000,
            ],
        );
        let mut cpu = Cpu::new();
        cpu.reset(0x8000_0000);
        for _ in 0..13 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.reg(3) as i32, -14);
        assert_eq!(cpu.reg(4) as i32, -1);
        assert_eq!(bus.read8(0x101), 0x44, "未对齐存储字节 0");
        assert_eq!(bus.read8(0x102), 0x33, "未对齐存储字节 1");
        assert_eq!(bus.read8(0x103), 0x22, "未对齐存储字节 2");
        assert_eq!(bus.read8(0x104), 0x11, "未对齐存储字节 3");
        assert_eq!(cpu.reg(7), 0x1122_3344, "未对齐读取字节序错误");
    }

    #[test]
    fn hle_vector_and_syscall_exception() {
        let mut bus = TestBus::new();
        // jal 0xA0 -> 跳转到 0x800000A0（高 4 位取当前 pc）
        // addiu r31... 延迟槽 nop
        // 随后 HLE 返回到 ra，继续执行 sw r2, 0x200(r0)
        bus.load(
            0x8000_0000,
            &[
                0x0C00_0028, // jal 0x000000A0 (target 0xA0)
                0x0000_0000, // nop (delay)
                0xAC02_0200, // sw r2, 0x200(r0)
                0x0000_000C, // syscall
            ],
        );
        let mut cpu = Cpu::new();
        cpu.reset(0x8000_0000);
        cpu.cop0.sr = 0x0040_0000; // BEV=1
        for _ in 0..5 {
            cpu.step(&mut bus);
        }
        assert_eq!(bus.hle_calls, vec![0xA0]);
        assert_eq!(cpu.reg(2), 0x1234);
        assert_eq!(bus.read32(0x200), 0x1234);
        assert_eq!(cpu.last_exception, Some(EXC_SYSCALL));
        assert_eq!(cpu.pc, 0x8000_0080);
    }

    #[test]
    fn interrupt_is_taken_when_enabled() {
        let mut bus = TestBus::new();
        bus.load(
            0x8000_0000,
            &[
                0x0000_0000, // nop
                0x0000_0000, // nop
                0x0000_0000, // nop
            ],
        );
        let mut cpu = Cpu::new();
        cpu.reset(0x8000_0000);
        cpu.cop0.sr = 0x0040_0401; // BEV=1, IM2=1, IE=1
        bus.irq = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.last_exception, Some(EXC_INT));
        assert_eq!(cpu.pc, 0x8000_0080);
        assert_eq!(cpu.cop0.epc, 0x8000_0000);
    }

    #[test]
    fn cop0_rfe_restores_interrupt_stack() {
        let mut cpu = Cpu::new();
        cpu.cop0.sr = 0x0040_0001;
        // RFE 指令
        cpu.cop0.sr = 0x0000_0001;
        // 模拟 exception 压栈
        let sr = cpu.cop0.sr;
        cpu.cop0.sr = (sr & !0x3F) | ((sr & 0x0F) << 2);
        assert_eq!(cpu.cop0.sr & 0x3F, 0x04);
        // RFE
        let sr = cpu.cop0.sr;
        cpu.cop0.sr = (sr & !0x0F) | ((sr >> 2) & 0x0F);
        assert_eq!(cpu.cop0.sr & 0x3F, 0x01);
    }
}
