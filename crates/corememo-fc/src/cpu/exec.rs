//! 6502 指令分发（含非官方指令）。

use super::Cpu;
use crate::bus::Bus;

impl Cpu {
    pub(super) fn exec(&mut self, opcode: u8, bus: &mut impl Bus) -> u32 {
        match opcode {
            // ============================ 0x00 - 0x0F ============================
            0x00 => {
                // BRK
                self.fetch(bus);
                self.service_interrupt(bus, 0xFFFE, true)
            }
            0x01 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.ora(v);
                6
            }
            0x02 | 0x12 | 0x22 | 0x32 | 0x42 | 0x52 | 0x62 | 0x72 => 2, // KIL/JAM：按 NOP 处理
            0x03 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                8
            }
            0x04 => {
                self.zp(bus);
                3
            }
            0x05 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.ora(v);
                3
            }
            0x06 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                5
            }
            0x07 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                5
            }
            0x08 => {
                // PHP
                self.push(bus, self.p | 0x30);
                3
            }
            0x09 => {
                let v = self.fetch(bus);
                self.ora(v);
                2
            }
            0x0A => {
                self.a = self.asl(self.a);
                2
            }
            0x0B | 0x2B => {
                // ANC imm
                let v = self.fetch(bus);
                self.a &= v;
                self.set_zn(self.a);
                let c = self.a & 0x80 != 0;
                self.set_flag(super::FLAG_C, c);
                2
            }
            0x0C => {
                self.abs(bus);
                4
            }
            0x0D => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.ora(v);
                4
            }
            0x0E => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                6
            }
            0x0F => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                6
            }

            // ============================ 0x10 - 0x1F ============================
            0x10 => {
                let c = !self.flag(super::FLAG_N);
                self.branch(bus, c)
            }
            0x11 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.ora(v);
                5 + c as u32
            }
            0x13 => {
                let (a, _) = self.ind_y(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                8
            }
            0x14 => {
                self.zp_x(bus);
                4
            }
            0x15 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.ora(v);
                4
            }
            0x16 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                6
            }
            0x17 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                6
            }
            0x18 => {
                self.p &= !super::FLAG_C;
                2
            }
            0x19 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.ora(v);
                4 + c as u32
            }
            0x1A => 2,
            0x1B => {
                let (a, _) = self.abs_y(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                7
            }
            0x1C => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0x1D => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.ora(v);
                4 + c as u32
            }
            0x1E => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                7
            }
            0x1F => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.asl(v);
                bus.write(a, r);
                self.ora(r);
                7
            }

            // ============================ 0x20 - 0x2F ============================
            0x20 => {
                // JSR
                let target = self.fetch16(bus);
                let ret = self.pc.wrapping_sub(1);
                self.push(bus, (ret >> 8) as u8);
                self.push(bus, ret as u8);
                self.pc = target;
                6
            }
            0x21 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.and(v);
                6
            }
            0x23 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                8
            }
            0x24 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.bit(v);
                3
            }
            0x25 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.and(v);
                3
            }
            0x26 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                5
            }
            0x27 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                5
            }
            0x28 => {
                // PLP
                let v = self.pop(bus);
                self.p = (v & !super::FLAG_B) | super::FLAG_U;
                4
            }
            0x29 => {
                let v = self.fetch(bus);
                self.and(v);
                2
            }
            0x2A => {
                self.a = self.rol(self.a);
                2
            }
            0x2C => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.bit(v);
                4
            }
            0x2D => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.and(v);
                4
            }
            0x2E => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                6
            }
            0x2F => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                6
            }

            // ============================ 0x30 - 0x3F ============================
            0x30 => {
                let c = self.flag(super::FLAG_N);
                self.branch(bus, c)
            }
            0x31 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.and(v);
                5 + c as u32
            }
            0x33 => {
                let (a, _) = self.ind_y(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                8
            }
            0x34 => {
                self.zp_x(bus);
                4
            }
            0x35 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.and(v);
                4
            }
            0x36 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                6
            }
            0x37 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                6
            }
            0x38 => {
                self.p |= super::FLAG_C;
                2
            }
            0x39 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.and(v);
                4 + c as u32
            }
            0x3A => 2,
            0x3B => {
                let (a, _) = self.abs_y(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                7
            }
            0x3C => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0x3D => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.and(v);
                4 + c as u32
            }
            0x3E => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                7
            }
            0x3F => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.rol(v);
                bus.write(a, r);
                self.and(r);
                7
            }

            // ============================ 0x40 - 0x4F ============================
            0x40 => {
                // RTI
                let v = self.pop(bus);
                self.p = (v & !super::FLAG_B) | super::FLAG_U;
                let lo = self.pop(bus) as u16;
                let hi = self.pop(bus) as u16;
                self.pc = lo | (hi << 8);
                6
            }
            0x41 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.eor(v);
                6
            }
            0x43 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                8
            }
            0x44 => {
                self.zp(bus);
                3
            }
            0x45 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.eor(v);
                3
            }
            0x46 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                5
            }
            0x47 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                5
            }
            0x48 => {
                // PHA
                self.push(bus, self.a);
                3
            }
            0x49 => {
                let v = self.fetch(bus);
                self.eor(v);
                2
            }
            0x4A => {
                self.a = self.lsr(self.a);
                2
            }
            0x4B => {
                // ALR imm
                let v = self.fetch(bus);
                self.a &= v;
                self.a = self.lsr(self.a);
                2
            }
            0x4C => {
                // JMP abs
                self.pc = self.fetch16(bus);
                3
            }
            0x4D => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.eor(v);
                4
            }
            0x4E => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                6
            }
            0x4F => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                6
            }

            // ============================ 0x50 - 0x5F ============================
            0x50 => {
                let c = !self.flag(super::FLAG_V);
                self.branch(bus, c)
            }
            0x51 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.eor(v);
                5 + c as u32
            }
            0x53 => {
                let (a, _) = self.ind_y(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                8
            }
            0x54 => {
                self.zp_x(bus);
                4
            }
            0x55 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.eor(v);
                4
            }
            0x56 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                6
            }
            0x57 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                6
            }
            0x58 => {
                self.p &= !super::FLAG_I;
                2
            }
            0x59 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.eor(v);
                4 + c as u32
            }
            0x5A => 2,
            0x5B => {
                let (a, _) = self.abs_y(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                7
            }
            0x5C => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0x5D => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.eor(v);
                4 + c as u32
            }
            0x5E => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                7
            }
            0x5F => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.lsr(v);
                bus.write(a, r);
                self.eor(r);
                7
            }

            // ============================ 0x60 - 0x6F ============================
            0x60 => {
                // RTS
                let lo = self.pop(bus) as u16;
                let hi = self.pop(bus) as u16;
                self.pc = (lo | (hi << 8)).wrapping_add(1);
                6
            }
            0x61 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.adc(v);
                6
            }
            0x63 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                8
            }
            0x64 => {
                self.zp(bus);
                3
            }
            0x65 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.adc(v);
                3
            }
            0x66 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                5
            }
            0x67 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                5
            }
            0x68 => {
                // PLA
                self.a = self.pop(bus);
                self.set_zn(self.a);
                4
            }
            0x69 => {
                let v = self.fetch(bus);
                self.adc(v);
                2
            }
            0x6A => {
                self.a = self.ror(self.a);
                2
            }
            0x6B => {
                // ARR imm
                let v = self.fetch(bus);
                self.a &= v;
                let r = self.ror(self.a);
                self.a = r;
                let c = r & 0x40 != 0;
                let vflag = ((r >> 6) ^ (r >> 5)) & 1 != 0;
                self.set_flag(super::FLAG_C, c);
                self.set_flag(super::FLAG_V, vflag);
                2
            }
            0x6C => {
                // JMP (ind)：指针跨页时高字节回绕
                let ptr = self.fetch16(bus);
                let lo = bus.read(ptr) as u16;
                let hi_addr = if ptr & 0x00FF == 0x00FF { ptr & 0xFF00 } else { ptr + 1 };
                let hi = bus.read(hi_addr) as u16;
                self.pc = lo | (hi << 8);
                5
            }
            0x6D => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.adc(v);
                4
            }
            0x6E => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                6
            }
            0x6F => {
                let a = self.abs(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                6
            }

            // ============================ 0x70 - 0x7F ============================
            0x70 => {
                let c = self.flag(super::FLAG_V);
                self.branch(bus, c)
            }
            0x71 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.adc(v);
                5 + c as u32
            }
            0x73 => {
                let (a, _) = self.ind_y(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                8
            }
            0x74 => {
                self.zp_x(bus);
                4
            }
            0x75 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.adc(v);
                4
            }
            0x76 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                6
            }
            0x77 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                6
            }
            0x78 => {
                self.p |= super::FLAG_I;
                2
            }
            0x79 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.adc(v);
                4 + c as u32
            }
            0x7A => 2,
            0x7B => {
                let (a, _) = self.abs_y(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                7
            }
            0x7C => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0x7D => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.adc(v);
                4 + c as u32
            }
            0x7E => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                7
            }
            0x7F => {
                let (a, _) = self.abs_x(bus);
                let v = bus.read(a);
                let r = self.ror(v);
                bus.write(a, r);
                self.adc(r);
                7
            }

            // ============================ 0x80 - 0x8F ============================
            0x80 | 0x82 | 0x89 => {
                self.fetch(bus);
                2
            }
            0x81 => {
                let a = self.ind_x(bus);
                bus.write(a, self.a);
                6
            }
            0x83 => {
                let a = self.ind_x(bus);
                bus.write(a, self.a & self.x);
                6
            }
            0x84 => {
                let a = self.zp(bus);
                bus.write(a, self.y);
                3
            }
            0x85 => {
                let a = self.zp(bus);
                bus.write(a, self.a);
                3
            }
            0x86 => {
                let a = self.zp(bus);
                bus.write(a, self.x);
                3
            }
            0x87 => {
                let a = self.zp(bus);
                bus.write(a, self.a & self.x);
                3
            }
            0x88 => {
                // DEY
                self.y = self.y.wrapping_sub(1);
                self.set_zn(self.y);
                2
            }
            0x8A => {
                // TXA
                self.a = self.x;
                self.set_zn(self.a);
                2
            }
            0x8B => {
                // XAA imm（不稳定指令，近似实现）
                let v = self.fetch(bus);
                self.a = self.x & v;
                self.set_zn(self.a);
                2
            }
            0x8C => {
                let a = self.abs(bus);
                bus.write(a, self.y);
                4
            }
            0x8D => {
                let a = self.abs(bus);
                bus.write(a, self.a);
                4
            }
            0x8E => {
                let a = self.abs(bus);
                bus.write(a, self.x);
                4
            }
            0x8F => {
                let a = self.abs(bus);
                bus.write(a, self.a & self.x);
                4
            }

            // ============================ 0x90 - 0x9F ============================
            0x90 => {
                let c = !self.flag(super::FLAG_C);
                self.branch(bus, c)
            }
            0x91 => {
                let (a, _) = self.ind_y(bus);
                bus.write(a, self.a);
                6
            }
            0x93 => {
                // AHX (ind),Y（不稳定指令，近似实现）
                let (a, _) = self.ind_y(bus);
                bus.write(a, self.a & self.x);
                6
            }
            0x94 => {
                let a = self.zp_x(bus);
                bus.write(a, self.y);
                4
            }
            0x95 => {
                let a = self.zp_x(bus);
                bus.write(a, self.a);
                4
            }
            0x96 => {
                let a = self.zp_y(bus);
                bus.write(a, self.x);
                4
            }
            0x97 => {
                let a = self.zp_y(bus);
                bus.write(a, self.a & self.x);
                4
            }
            0x98 => {
                // TYA
                self.a = self.y;
                self.set_zn(self.a);
                2
            }
            0x99 => {
                let (a, _) = self.abs_y(bus);
                bus.write(a, self.a);
                5
            }
            0x9A => {
                // TXS
                self.sp = self.x;
                2
            }
            0x9B => {
                // TAS abs,Y（不稳定指令，近似实现）
                let (a, _) = self.abs_y(bus);
                self.sp = self.a & self.x;
                bus.write(a, self.sp);
                5
            }
            0x9C => {
                // SHY abs,X（不稳定指令，近似实现）
                let (a, _) = self.abs_x(bus);
                bus.write(a, self.y);
                5
            }
            0x9D => {
                let (a, _) = self.abs_x(bus);
                bus.write(a, self.a);
                5
            }
            0x9E => {
                // SHX abs,Y（不稳定指令，近似实现）
                let (a, _) = self.abs_y(bus);
                bus.write(a, self.x);
                5
            }
            0x9F => {
                // AHX abs,Y（不稳定指令，近似实现）
                let (a, _) = self.abs_y(bus);
                bus.write(a, self.a & self.x);
                5
            }

            // ============================ 0xA0 - 0xAF ============================
            0xA0 => {
                // LDY imm
                self.y = self.fetch(bus);
                self.set_zn(self.y);
                2
            }
            0xA1 => {
                let a = self.ind_x(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                6
            }
            0xA2 => {
                // LDX imm
                self.x = self.fetch(bus);
                self.set_zn(self.x);
                2
            }
            0xA3 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                6
            }
            0xA4 => {
                let a = self.zp(bus);
                self.y = bus.read(a);
                self.set_zn(self.y);
                3
            }
            0xA5 => {
                let a = self.zp(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                3
            }
            0xA6 => {
                let a = self.zp(bus);
                self.x = bus.read(a);
                self.set_zn(self.x);
                3
            }
            0xA7 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                3
            }
            0xA8 => {
                // TAY
                self.y = self.a;
                self.set_zn(self.y);
                2
            }
            0xA9 => {
                // LDA imm
                self.a = self.fetch(bus);
                self.set_zn(self.a);
                2
            }
            0xAA => {
                // TAX
                self.x = self.a;
                self.set_zn(self.x);
                2
            }
            0xAB => {
                // LAX imm（LXA，不稳定指令，近似实现）
                let v = self.fetch(bus);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                2
            }
            0xAC => {
                let a = self.abs(bus);
                self.y = bus.read(a);
                self.set_zn(self.y);
                4
            }
            0xAD => {
                let a = self.abs(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                4
            }
            0xAE => {
                let a = self.abs(bus);
                self.x = bus.read(a);
                self.set_zn(self.x);
                4
            }
            0xAF => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                4
            }

            // ============================ 0xB0 - 0xBF ============================
            0xB0 => {
                let c = self.flag(super::FLAG_C);
                self.branch(bus, c)
            }
            0xB1 => {
                let (a, c) = self.ind_y(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                5 + c as u32
            }
            0xB3 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                5 + c as u32
            }
            0xB4 => {
                let a = self.zp_x(bus);
                self.y = bus.read(a);
                self.set_zn(self.y);
                4
            }
            0xB5 => {
                let a = self.zp_x(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                4
            }
            0xB6 => {
                let a = self.zp_y(bus);
                self.x = bus.read(a);
                self.set_zn(self.x);
                4
            }
            0xB7 => {
                let a = self.zp_y(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                4
            }
            0xB8 => {
                self.p &= !super::FLAG_V;
                2
            }
            0xB9 => {
                let (a, c) = self.abs_y(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                4 + c as u32
            }
            0xBA => {
                // TSX
                self.x = self.sp;
                self.set_zn(self.x);
                2
            }
            0xBB => {
                // LAS abs,Y
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a) & self.sp;
                self.a = v;
                self.x = v;
                self.sp = v;
                self.set_zn(v);
                4 + c as u32
            }
            0xBC => {
                let (a, c) = self.abs_x(bus);
                self.y = bus.read(a);
                self.set_zn(self.y);
                4 + c as u32
            }
            0xBD => {
                let (a, c) = self.abs_x(bus);
                self.a = bus.read(a);
                self.set_zn(self.a);
                4 + c as u32
            }
            0xBE => {
                let (a, c) = self.abs_y(bus);
                self.x = bus.read(a);
                self.set_zn(self.x);
                4 + c as u32
            }
            0xBF => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.a = v;
                self.x = v;
                self.set_zn(v);
                4 + c as u32
            }

            // ============================ 0xC0 - 0xCF ============================
            0xC0 => {
                let v = self.fetch(bus);
                self.cmp(self.y, v);
                2
            }
            0xC1 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                6
            }
            0xC2 | 0xE2 => {
                self.fetch(bus);
                2
            }
            0xC3 => {
                let a = self.ind_x(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                8
            }
            0xC4 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.cmp(self.y, v);
                3
            }
            0xC5 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                3
            }
            0xC6 => {
                let a = self.zp(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                5
            }
            0xC7 => {
                let a = self.zp(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                5
            }
            0xC8 => {
                // INY
                self.y = self.y.wrapping_add(1);
                self.set_zn(self.y);
                2
            }
            0xC9 => {
                let v = self.fetch(bus);
                self.cmp(self.a, v);
                2
            }
            0xCA => {
                // DEX
                self.x = self.x.wrapping_sub(1);
                self.set_zn(self.x);
                2
            }
            0xCB => {
                // SBX imm（AXS）
                let v = self.fetch(bus);
                let ax = self.a & self.x;
                self.set_flag(super::FLAG_C, ax >= v);
                self.x = ax.wrapping_sub(v);
                self.set_zn(self.x);
                2
            }
            0xCC => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.cmp(self.y, v);
                4
            }
            0xCD => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                4
            }
            0xCE => {
                let a = self.abs(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                6
            }
            0xCF => {
                let a = self.abs(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                6
            }

            // ============================ 0xD0 - 0xDF ============================
            0xD0 => {
                let c = !self.flag(super::FLAG_Z);
                self.branch(bus, c)
            }
            0xD1 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                5 + c as u32
            }
            0xD3 => {
                let (a, _) = self.ind_y(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                8
            }
            0xD4 => {
                self.zp_x(bus);
                4
            }
            0xD5 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                4
            }
            0xD6 => {
                let a = self.zp_x(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                6
            }
            0xD7 => {
                let a = self.zp_x(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                6
            }
            0xD8 => {
                self.p &= !super::FLAG_D;
                2
            }
            0xD9 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                4 + c as u32
            }
            0xDA => 2,
            0xDB => {
                let (a, _) = self.abs_y(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                7
            }
            0xDC => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0xDD => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.cmp(self.a, v);
                4 + c as u32
            }
            0xDE => {
                let (a, _) = self.abs_x(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                7
            }
            0xDF => {
                let (a, _) = self.abs_x(bus);
                let v = self.dec(bus.read(a));
                bus.write(a, v);
                self.cmp(self.a, v);
                7
            }

            // ============================ 0xE0 - 0xEF ============================
            0xE0 => {
                let v = self.fetch(bus);
                self.cmp(self.x, v);
                2
            }
            0xE1 => {
                let a = self.ind_x(bus);
                let v = bus.read(a);
                self.sbc(v);
                6
            }
            0xE3 => {
                let a = self.ind_x(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                8
            }
            0xE4 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.cmp(self.x, v);
                3
            }
            0xE5 => {
                let a = self.zp(bus);
                let v = bus.read(a);
                self.sbc(v);
                3
            }
            0xE6 => {
                let a = self.zp(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                5
            }
            0xE7 => {
                let a = self.zp(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                5
            }
            0xE8 => {
                // INX
                self.x = self.x.wrapping_add(1);
                self.set_zn(self.x);
                2
            }
            0xE9 | 0xEB => {
                let v = self.fetch(bus);
                self.sbc(v);
                2
            }
            0xEA => 2,
            0xEC => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.cmp(self.x, v);
                4
            }
            0xED => {
                let a = self.abs(bus);
                let v = bus.read(a);
                self.sbc(v);
                4
            }
            0xEE => {
                let a = self.abs(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                6
            }
            0xEF => {
                let a = self.abs(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                6
            }

            // ============================ 0xF0 - 0xFF ============================
            0xF0 => {
                let c = self.flag(super::FLAG_Z);
                self.branch(bus, c)
            }
            0xF1 => {
                let (a, c) = self.ind_y(bus);
                let v = bus.read(a);
                self.sbc(v);
                5 + c as u32
            }
            0xF3 => {
                let (a, _) = self.ind_y(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                8
            }
            0xF4 => {
                self.zp_x(bus);
                4
            }
            0xF5 => {
                let a = self.zp_x(bus);
                let v = bus.read(a);
                self.sbc(v);
                4
            }
            0xF6 => {
                let a = self.zp_x(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                6
            }
            0xF7 => {
                let a = self.zp_x(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                6
            }
            0xF8 => {
                self.p |= super::FLAG_D;
                2
            }
            0xF9 => {
                let (a, c) = self.abs_y(bus);
                let v = bus.read(a);
                self.sbc(v);
                4 + c as u32
            }
            0xFA => 2,
            0xFB => {
                let (a, _) = self.abs_y(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                7
            }
            0xFC => {
                let (_, c) = self.abs_x(bus);
                4 + c as u32
            }
            0xFD => {
                let (a, c) = self.abs_x(bus);
                let v = bus.read(a);
                self.sbc(v);
                4 + c as u32
            }
            0xFE => {
                let (a, _) = self.abs_x(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                7
            }
            0xFF => {
                let (a, _) = self.abs_x(bus);
                let v = self.inc(bus.read(a));
                bus.write(a, v);
                self.sbc(v);
                7
            }

            _ => 2,
        }
    }
}
