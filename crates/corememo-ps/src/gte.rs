//! GTE（Geometry Transformation Engine，COP2）定点几何协处理器。
//!
//! 实现 PS1 常用的投影 / 光照 / 颜色 / 深度队列命令，寄存器以 16 位打包形式存储，
//! 内部使用 `i64` 累加并按硬件规则做 16 位 / 44 位饱和与 FLAG 标记。

/// 饱和 / 溢出标记位（FLAG 寄存器 bit 位置）。
pub mod flag {
    pub const MAC1_POS: u32 = 30;
    pub const MAC2_POS: u32 = 29;
    pub const MAC3_POS: u32 = 28;
    pub const MAC1_NEG: u32 = 27;
    pub const MAC2_NEG: u32 = 26;
    pub const MAC3_NEG: u32 = 25;
    pub const IR1_SAT: u32 = 24;
    pub const IR2_SAT: u32 = 23;
    pub const IR3_SAT: u32 = 22;
    pub const COLOR_R: u32 = 21;
    pub const COLOR_G: u32 = 20;
    pub const COLOR_B: u32 = 19;
    pub const SZ3_OTZ: u32 = 18;
    pub const DIV_OVF: u32 = 17;
    pub const MAC0_POS: u32 = 16;
    pub const MAC0_NEG: u32 = 15;
    pub const SX2_SAT: u32 = 14;
    pub const SY2_SAT: u32 = 13;
    pub const IR0_SAT: u32 = 12;
}

#[derive(Clone)]
pub struct Gte {
    /// 数据寄存器 0..31（VXY0..LZCR）。
    pub d: [u32; 32],
    /// 控制寄存器 0..31（RT..FLAG）。
    pub c: [u32; 32],
    /// 44 位 MAC 累加器（MAC0..MAC3），d[24..28] 为其低 32 位视图。
    mac: [i64; 4],
}

impl Default for Gte {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn s16(v: u32) -> i64 {
    (v as u16 as i16) as i64
}

#[inline]
fn s32(v: u32) -> i64 {
    (v as i32) as i64
}

#[inline]
fn lo16(v: u32) -> i64 {
    s16(v & 0xFFFF)
}

#[inline]
fn hi16(v: u32) -> i64 {
    s16(v >> 16)
}

impl Gte {
    pub fn new() -> Self {
        let mut c = [0u32; 32];
        c[31] = 0x8000_0000;
        Self { d: [0; 32], c, mac: [0; 4] }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    // ------------------------------------------------------------------
    // 寄存器读写
    // ------------------------------------------------------------------

    pub fn read_data(&self, reg: u32) -> u32 {
        self.d[(reg & 31) as usize]
    }

    pub fn write_data(&mut self, reg: u32, val: u32) {
        let reg = (reg & 31) as usize;
        match reg {
            28 => {
                // IRGB：5 位颜色分量写入 IR1..IR3（左移 7 位）
                let r = (val & 0x1F) << 7;
                let g = ((val >> 5) & 0x1F) << 7;
                let b = ((val >> 10) & 0x1F) << 7;
                self.d[9] = (r as i16 as i32) as u32;
                self.d[10] = (g as i16 as i32) as u32;
                self.d[11] = (b as i16 as i32) as u32;
            }
            30 => {
                // LZCS：写入后计算前导符号位数到 LZCR
                self.d[30] = val;
                let lz = if val == 0 || val == 0xFFFF_FFFF {
                    32
                } else if (val & 0x8000_0000) != 0 {
                    (!val).leading_zeros()
                } else {
                    val.leading_zeros()
                };
                self.d[31] = lz;
            }
            31 => {} // LZCR 只读
            24..=27 => {
                self.mac[reg - 24] = s32(val);
                self.d[reg] = val;
            }
            _ => self.d[reg] = val,
        }
    }

    pub fn read_ctrl(&self, reg: u32) -> u32 {
        self.c[(reg & 31) as usize]
    }

    pub fn write_ctrl(&mut self, reg: u32, val: u32) {
        let reg = (reg & 31) as usize;
        if reg == 31 {
            return; // FLAG 只读（写清除错误位）
        }
        self.c[reg] = val;
    }

    // ------------------------------------------------------------------
    // 内部工具
    // ------------------------------------------------------------------

    fn set_flag(&mut self, bit: u32) {
        self.c[31] |= 1 << bit;
    }

    fn clear_flags(&mut self) {
        self.c[31] = 0x8000_0000;
    }

    #[inline]
    fn ir(&self, i: usize) -> i64 {
        s16(self.d[8 + i])
    }

    #[allow(dead_code)]
    fn set_ir0(&mut self, val: i64) -> i64 {
        let v = self.sat16(val, flag::IR0_SAT);
        self.d[8] = (v as i16 as i32) as u32;
        v
    }

    fn set_ir(&mut self, idx: usize, val: i64, lm: bool) -> i64 {
        let (lo, hi) = if lm { (0i64, 0x7FFF) } else { (-0x8000, 0x7FFF) };
        let (v, sat) = if val > hi {
            (hi, true)
        } else if val < lo {
            (lo, true)
        } else {
            (val, false)
        };
        if sat {
            let bit = match idx {
                1 => flag::IR1_SAT,
                2 => flag::IR2_SAT,
                3 => flag::IR3_SAT,
                _ => flag::IR0_SAT,
            };
            self.set_flag(bit);
        }
        self.d[8 + idx] = (v as i16 as i32) as u32;
        v
    }

    #[allow(dead_code)]
    fn sat16(&mut self, val: i64, bit: u32) -> i64 {
        if val > 0x7FFF {
            self.set_flag(bit);
            0x7FFF
        } else if val < -0x8000 {
            self.set_flag(bit);
            -0x8000
        } else {
            val
        }
    }

    fn set_mac(&mut self, idx: usize, val: i64) {
        // MAC1..3 为 44 位有符号，溢出到 43 位时标记正/负溢出并饱和。
        let (v, pos, neg) = match idx {
            1 => (val, flag::MAC1_POS, flag::MAC1_NEG),
            2 => (val, flag::MAC2_POS, flag::MAC2_NEG),
            3 => (val, flag::MAC3_POS, flag::MAC3_NEG),
            _ => {
                self.mac[0] = val;
                self.d[24] = val as i32 as u32;
                return;
            }
        };
        let max = (1i64 << 43) - 1;
        let min = -(1i64 << 43);
        let v = if v > max {
            self.set_flag(pos);
            max
        } else if v < min {
            self.set_flag(neg);
            min
        } else {
            v
        };
        self.mac[idx] = v;
        self.d[24 + idx] = v as i32 as u32;
    }

    fn set_mac0(&mut self, val: i64) {
        let max = i32::MAX as i64;
        let min = i32::MIN as i64;
        let v = if val > max {
            self.set_flag(flag::MAC0_POS);
            max
        } else if val < min {
            self.set_flag(flag::MAC0_NEG);
            min
        } else {
            val
        };
        self.mac[0] = v;
        self.d[24] = v as i32 as u32;
    }

    fn push_sxy(&mut self, x: i64, y: i64) {
        let x = if x < -0x400 {
            self.set_flag(flag::SX2_SAT);
            -0x400
        } else if x > 0x3FF {
            self.set_flag(flag::SX2_SAT);
            0x3FF
        } else {
            x
        };
        let y = if y < -0x400 {
            self.set_flag(flag::SY2_SAT);
            -0x400
        } else if y > 0x3FF {
            self.set_flag(flag::SY2_SAT);
            0x3FF
        } else {
            y
        };
        self.d[12] = self.d[13];
        self.d[13] = self.d[14];
        self.d[14] = ((x as u32 & 0xFFFF) | ((y as u32 & 0xFFFF) << 16)) as u32;
        self.d[15] = self.d[14];
    }

    fn push_sz(&mut self, z: i64) {
        let z = if z < 0 {
            self.set_flag(flag::SZ3_OTZ);
            0
        } else if z > 0xFFFF {
            self.set_flag(flag::SZ3_OTZ);
            0xFFFF
        } else {
            z
        };
        self.d[16] = self.d[17];
        self.d[17] = self.d[18];
        self.d[18] = self.d[19];
        self.d[19] = z as u32 & 0xFFFF;
    }

    fn set_rgb(&mut self, idx: usize, r: i64, g: i64, b: i64) {
        let r = self.sat_color(r, flag::COLOR_R);
        let g = self.sat_color(g, flag::COLOR_G);
        let b = self.sat_color(b, flag::COLOR_B);
        let reg = if idx == 0 { 6 } else if idx == 1 { 20 } else { 21 };
        self.d[reg] = ((r as u32) & 0xFF) | (((g as u32) & 0xFF) << 8) | (((b as u32) & 0xFF) << 16);
    }

    fn sat_color(&mut self, v: i64, bit: u32) -> i64 {
        if v < 0 {
            self.set_flag(bit);
            0
        } else if v > 0xFF {
            self.set_flag(bit);
            0xFF
        } else {
            v
        }
    }

    /// 取旋转矩阵 RT 的 3x3（行主序）。
    fn matrix_rt(&self) -> [[i64; 3]; 3] {
        let c = &self.c;
        [
            [lo16(c[0]), hi16(c[0]), lo16(c[1])],
            [hi16(c[1]), lo16(c[2]), hi16(c[2])],
            [lo16(c[3]), hi16(c[3]), lo16(c[4])],
        ]
    }

    fn matrix_l(&self) -> [[i64; 3]; 3] {
        let c = &self.c;
        [
            [lo16(c[8]), hi16(c[8]), lo16(c[9])],
            [hi16(c[9]), lo16(c[10]), hi16(c[10])],
            [lo16(c[11]), hi16(c[11]), lo16(c[12])],
        ]
    }

    fn matrix_lr(&self) -> [[i64; 3]; 3] {
        let c = &self.c;
        let rt = self.matrix_rt();
        // 硬件 bug：LR 矩阵第三列实际取自 RT 矩阵第三列。
        [
            [lo16(c[16]), hi16(c[16]), rt[0][2]],
            [lo16(c[17]), hi16(c[17]), rt[1][2]],
            [lo16(c[18]), hi16(c[18]), rt[2][2]],
        ]
    }

    fn vector(&self, v: u32) -> [i64; 3] {
        match v & 3 {
            0 => [lo16(self.d[0]), hi16(self.d[0]), s16(self.d[1])],
            1 => [lo16(self.d[2]), hi16(self.d[2]), s16(self.d[3])],
            2 => [lo16(self.d[4]), hi16(self.d[4]), s16(self.d[5])],
            _ => [self.ir(1), self.ir(2), self.ir(3)],
        }
    }

    fn translation(&self, cv: u32) -> [i64; 3] {
        match cv & 3 {
            0 => [s32(self.c[5]), s32(self.c[6]), s32(self.c[7])],
            1 => [s32(self.c[13]), s32(self.c[14]), s32(self.c[15])],
            2 => [s32(self.c[21]), s32(self.c[22]), s32(self.c[23])],
            _ => [0, 0, 0],
        }
    }

    /// 矩阵乘向量 + 平移，写入 MAC1..3 并返回（未做移位的结果）。
    fn mul_vec(&mut self, m: &[[i64; 3]; 3], v: [i64; 3], t: [i64; 3], shift: u32) -> [i64; 3] {
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = (t[i] << 12) + m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2];
            out[i] = acc;
            self.set_mac(i + 1, acc >> shift);
        }
        [self.mac[1], self.mac[2], self.mac[3]]
    }

    // ------------------------------------------------------------------
    // 命令入口
    // ------------------------------------------------------------------

    pub fn command(&mut self, instr: u32) {
        self.clear_flags();
        let cmd = instr & 0x3F;
        let sf = (instr & (1 << 19)) != 0;
        let shift = if sf { 0u32 } else { 12u32 };
        let mx = (instr >> 17) & 3;
        let v = (instr >> 15) & 3;
        let cv = (instr >> 13) & 3;
        let lm = (instr & (1 << 10)) != 0;

        match cmd {
            0x01 => self.rtps(shift, lm),
            0x06 => self.nclip(),
            0x0C => self.op(shift, lm),
            0x10 => self.dpcs(shift, lm),
            0x11 => self.intpl(shift, lm),
            0x12 => self.mvmva(mx, v, cv, shift, lm),
            0x13 => self.ncds(shift, lm),
            0x14 => self.cdp(shift, lm),
            0x16 => self.ncdt(shift, lm),
            0x1B => self.ncs(shift, lm),
            0x1E => self.nct(shift, lm),
            0x28 => self.sqr(shift, lm),
            0x29 => self.dcpl(shift, lm),
            0x2A => self.dpct(shift, lm),
            0x2D => self.avsz(3),
            0x2E => self.avsz(4),
            0x30 => self.rtpt(shift, lm),
            0x3D => self.gpf(shift, lm),
            0x3E => self.gpl(shift, lm),
            0x3F => self.ncct(shift, lm),
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // 投影类命令
    // ------------------------------------------------------------------

    fn project_vertex(&mut self, m: &[[i64; 3]; 3], v: [i64; 3], t: [i64; 3], shift: u32, lm: bool) {
        let mac = self.mul_vec(m, v, t, shift);
        let ir1 = self.set_ir(1, mac[0], lm);
        let ir2 = self.set_ir(2, mac[1], lm);
        let ir3 = self.set_ir(3, mac[2], lm);
        let _ = (ir1, ir2, ir3);

        let z = self.mac[3];
        let sz = if z < 0 {
            self.set_flag(flag::SZ3_OTZ);
            0
        } else if z > 0xFFFF {
            self.set_flag(flag::SZ3_OTZ);
            0xFFFF
        } else {
            z
        };
        self.push_sz(sz);

        let h = (self.c[26] & 0xFFFF) as i64;
        let q = if h == 0 || sz == 0 {
            self.set_flag(flag::DIV_OVF);
            0x1FFFFi64
        } else {
            let q = (h * 0x20000 / sz + 1) / 2;
            if q > 0x1FFFF {
                self.set_flag(flag::DIV_OVF);
                0x1FFFF
            } else {
                q
            }
        };
        let ofx = s32(self.c[24]);
        let ofy = s32(self.c[25]);
        let sx = ofx + ((self.mac[1] * q) >> 16);
        let sy = ofy + ((self.mac[2] * q) >> 16);
        self.push_sxy(sx, sy);
    }

    fn rtps(&mut self, shift: u32, lm: bool) {
        let m = self.matrix_rt();
        let v = self.vector(0);
        let t = [s32(self.c[5]), s32(self.c[6]), s32(self.c[7])];
        self.project_vertex(&m, v, t, shift, lm);
    }

    fn rtpt(&mut self, shift: u32, lm: bool) {
        let m = self.matrix_rt();
        let t = [s32(self.c[5]), s32(self.c[6]), s32(self.c[7])];
        for i in 0..3 {
            let v = self.vector(i);
            self.project_vertex(&m, v, t, shift, lm);
        }
    }

    fn nclip(&mut self) {
        let sx0 = lo16(self.d[12]);
        let sy0 = hi16(self.d[12]);
        let sx1 = lo16(self.d[13]);
        let sy1 = hi16(self.d[13]);
        let sx2 = lo16(self.d[14]);
        let sy2 = hi16(self.d[14]);
        let val = sx0 * (sy1 - sy2) + sx1 * (sy2 - sy0) + sx2 * (sy0 - sy1);
        self.set_mac0(val);
    }

    fn avsz(&mut self, n: usize) {
        let mut sum = 0i64;
        let start = if n == 3 { 1 } else { 0 };
        for i in start..4 {
            sum += (self.d[16 + i] & 0xFFFF) as i64;
        }
        let zsf = if n == 3 { lo16(self.c[29]) } else { lo16(self.c[30]) };
        let val = zsf * sum;
        self.set_mac0(val);
        let otz = self.mac[0] >> 12;
        let otz = if otz < 0 {
            self.set_flag(flag::SZ3_OTZ);
            0
        } else if otz > 0xFFFF {
            self.set_flag(flag::SZ3_OTZ);
            0xFFFF
        } else {
            otz
        };
        self.d[7] = (otz as u32) & 0xFFFF;
    }

    fn mvmva(&mut self, mx: u32, v: u32, cv: u32, shift: u32, lm: bool) {
        let m = match mx & 3 {
            0 => self.matrix_rt(),
            1 => self.matrix_l(),
            2 => self.matrix_lr(),
            _ => [[0i64; 3]; 3],
        };
        let vec = self.vector(v);
        let t = self.translation(cv);
        let mac = self.mul_vec(&m, vec, t, shift);
        for i in 0..3 {
            self.set_ir(i + 1, mac[i], lm);
        }
    }

    fn sqr(&mut self, shift: u32, lm: bool) {
        for i in 1..=3 {
            let v = self.ir(i);
            let acc = v * v;
            self.set_mac(i, acc >> shift);
            self.set_ir(i, self.mac[i], lm);
        }
    }

    // ------------------------------------------------------------------
    // 光照 / 颜色类命令
    // ------------------------------------------------------------------

    /// 颜色矩阵乘法：MAC_R/G/B = (BK<<12) + LR/LG/LB * IR1..3，再右移 shift。
    fn color_mix(&mut self, shift: u32, lm: bool, store_ir: bool) {
        let c = &self.c;
        let lr = [
            [lo16(c[16]), hi16(c[16]), lo16(c[17])],
            [hi16(c[17]), lo16(c[18]), hi16(c[18])],
            [lo16(c[19]), hi16(c[19]), lo16(c[20])],
        ];
        let bk = [s32(c[13]), s32(c[14]), s32(c[15])];
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        let mut rgb = [0i64; 3];
        for i in 0..3 {
            let acc = (bk[i] << 12) + lr[i][0] * ir[0] + lr[i][1] * ir[1] + lr[i][2] * ir[2];
            self.set_mac(i + 1, acc >> shift);
            let mac = self.mac[i + 1];
            let irv = mac >> 4; // 12.0 定点 → 8 位颜色
            rgb[i] = irv;
            if store_ir {
                self.set_ir(i + 1, mac >> 4, lm);
            }
        }
        self.set_rgb(0, rgb[0], rgb[1], rgb[2]);
    }

    fn light_vec(&mut self, idx: usize, shift: u32, lm: bool) -> [i64; 3] {
        let m = self.matrix_l();
        let v = self.vector(idx as u32);
        let mac = self.mul_vec(&m, v, [0, 0, 0], shift);
        [self.set_ir(1, mac[0], lm), self.set_ir(2, mac[1], lm), self.set_ir(3, mac[2], lm)]
    }

    fn ncs(&mut self, shift: u32, lm: bool) {
        self.light_vec(0, shift, lm);
        self.color_mix(shift, lm, true);
    }

    fn nct(&mut self, shift: u32, lm: bool) {
        for i in 0..3 {
            self.light_vec(i, shift, lm);
            self.color_mix(shift, lm, true);
        }
    }

    fn ncct(&mut self, shift: u32, lm: bool) {
        for i in 0..3 {
            self.ncds(shift, lm);
            self.push_sz(self.mac[3]);
            let m = self.matrix_rt();
            let v = self.vector(i as u32);
            let t = [s32(self.c[5]), s32(self.c[6]), s32(self.c[7])];
            self.project_vertex(&m, v, t, shift, lm);
        }
    }

    fn ncds(&mut self, shift: u32, lm: bool) {
        let ir = self.light_vec(0, shift, lm);
        // 颜色向量与 IR 的归一化乘积（CD）
        let r = s32(self.d[6] & 0xFF);
        let g = s32((self.d[6] >> 8) & 0xFF);
        let b = s32((self.d[6] >> 16) & 0xFF);
        let cd = r * ir[0] + g * ir[1] + b * ir[2];
        self.set_mac(0, cd >> 8);
        let _ = self.mac[0];
        // 归一化 IR：IR * CD
        for i in 0..3 {
            let v = ir[i] * (cd >> 12);
            self.set_mac(i + 1, v);
            self.set_ir(i + 1, self.mac[i + 1], lm);
        }
        self.color_mix(shift, lm, true);
    }

    fn ncdt(&mut self, shift: u32, lm: bool) {
        for _ in 0..3 {
            self.ncds(shift, lm);
        }
    }

    fn cdp(&mut self, shift: u32, lm: bool) {
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        let r = s32(self.d[6] & 0xFF);
        let g = s32((self.d[6] >> 8) & 0xFF);
        let b = s32((self.d[6] >> 16) & 0xFF);
        let cd = r * ir[0] + g * ir[1] + b * ir[2];
        self.set_mac(0, cd >> 8);
        for i in 0..3 {
            let v = ir[i] * (cd >> 12);
            self.set_mac(i + 1, v);
            self.set_ir(i + 1, self.mac[i + 1], lm);
        }
        self.color_mix(shift, lm, true);
    }

    fn op(&mut self, shift: u32, lm: bool) {
        let m = self.matrix_rt();
        let v = self.vector(0);
        let t = [0, 0, 0];
        let mac = self.mul_vec(&m, v, t, shift);
        for i in 0..3 {
            self.set_ir(i + 1, mac[i], lm);
        }
    }

    fn dpcs(&mut self, shift: u32, lm: bool) {
        let rgb = self.d[6];
        let r = s32(rgb & 0xFF);
        let g = s32((rgb >> 8) & 0xFF);
        let b = s32((rgb >> 16) & 0xFF);
        let ir = [r << 4, g << 4, b << 4];
        for i in 0..3 {
            let acc = (self.ir(i + 1) << 12) + ir[i];
            self.set_mac(i + 1, acc >> shift);
            self.set_ir(i + 1, self.mac[i + 1], lm);
        }
        let c = &self.c;
        let bk = [s32(c[13]), s32(c[14]), s32(c[15])];
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = (bk[i] << 12) + self.ir(i + 1);
            self.set_mac(i + 1, acc >> 12);
            out[i] = self.mac[i + 1] >> 4;
        }
        self.set_rgb(0, out[0], out[1], out[2]);
    }

    fn dpct(&mut self, shift: u32, lm: bool) {
        let rgb = self.d[6];
        let src = [s32(rgb & 0xFF), s32((rgb >> 8) & 0xFF), s32((rgb >> 16) & 0xFF)];
        for _ in 0..3 {
            for i in 0..3 {
                let acc = (self.ir(i + 1) << 12) + (src[i] << 4);
                self.set_mac(i + 1, acc >> shift);
                self.set_ir(i + 1, self.mac[i + 1], lm);
            }
            let c = &self.c;
            let bk = [s32(c[13]), s32(c[14]), s32(c[15])];
            let mut out = [0i64; 3];
            for i in 0..3 {
                let acc = (bk[i] << 12) + self.ir(i + 1);
                self.set_mac(i + 1, acc >> 12);
                out[i] = self.mac[i + 1] >> 4;
            }
            self.set_rgb(0, out[0], out[1], out[2]);
        }
    }

    fn dcpl(&mut self, shift: u32, lm: bool) {
        let c = &self.c;
        let bk = [s32(c[13]), s32(c[14]), s32(c[15])];
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = (bk[i] << 12) + (self.ir(i + 1) << 4);
            self.set_mac(i + 1, acc >> shift);
            let v = self.mac[i + 1] >> 4;
            self.set_ir(i + 1, v, lm);
            out[i] = v;
        }
        self.set_rgb(0, out[0], out[1], out[2]);
    }

    fn intpl(&mut self, shift: u32, lm: bool) {
        let rgb = self.d[6];
        let r = s32(rgb & 0xFF);
        let g = s32((rgb >> 8) & 0xFF);
        let b = s32((rgb >> 16) & 0xFF);
        let c = &self.c;
        let bk = [s32(c[13]), s32(c[14]), s32(c[15])];
        let ir = [r << 4, g << 4, b << 4];
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = (bk[i] << 12) + (self.ir(i + 1) << 12) + ir[i];
            self.set_mac(i + 1, acc >> shift);
            let v = self.mac[i + 1] >> 4;
            self.set_ir(i + 1, v, lm);
            out[i] = v;
        }
        self.set_rgb(0, out[0], out[1], out[2]);
    }

    fn gpf(&mut self, shift: u32, lm: bool) {
        let rgb = self.d[6];
        let src = [s32(rgb & 0xFF), s32((rgb >> 8) & 0xFF), s32((rgb >> 16) & 0xFF)];
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = self.ir(i + 1) * src[i];
            self.set_mac(i + 1, acc >> shift);
            let v = self.mac[i + 1] >> 4;
            self.set_ir(i + 1, v, lm);
            out[i] = v;
        }
        self.set_rgb(0, out[0], out[1], out[2]);
    }

    fn gpl(&mut self, shift: u32, lm: bool) {
        let rgb = self.d[6];
        let src = [s32(rgb & 0xFF), s32((rgb >> 8) & 0xFF), s32((rgb >> 16) & 0xFF)];
        let mut out = [0i64; 3];
        for i in 0..3 {
            let acc = (self.ir(i + 1) << 12) + self.ir(i + 1) * src[i];
            self.set_mac(i + 1, acc >> shift);
            let v = self.mac[i + 1] >> 4;
            self.set_ir(i + 1, v, lm);
            out[i] = v;
        }
        self.set_rgb(0, out[0], out[1], out[2]);
    }

    /// 调试 / 测试用：直接设置 MAC 累加器。
    #[cfg(test)]
    pub(crate) fn debug_mac(&self) -> [i64; 4] {
        self.mac
    }

    pub fn save(&self, w: &mut corememo_core::StateWriter) {
        for v in self.d {
            w.u32(v);
        }
        for v in self.c {
            w.u32(v);
        }
        for m in self.mac {
            w.u64(m as u64);
        }
    }

    pub fn load(&mut self, r: &mut corememo_core::StateReader) -> Result<(), corememo_core::CoreError> {
        for v in self.d.iter_mut() {
            *v = r.u32()?;
        }
        for v in self.c.iter_mut() {
            *v = r.u32()?;
        }
        for m in self.mac.iter_mut() {
            *m = r.u64()? as i64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_v0(gte: &mut Gte, x: i32, y: i32, z: i32) {
        gte.d[0] = ((x as u32) & 0xFFFF) | (((y as u32) & 0xFFFF) << 16);
        gte.d[1] = (z as u32) & 0xFFFF;
    }

    fn set_identity_rt(gte: &mut Gte) {
        gte.c[0] = (0x1000 & 0xFFFF) | ((0u32) << 16);
        gte.c[1] = (0u32) | ((0u32) << 16);
        gte.c[2] = (0x1000 & 0xFFFF) | ((0u32) << 16);
        gte.c[3] = (0u32) | ((0u32) << 16);
        gte.c[4] = 0x1000;
    }

    #[test]
    fn rtps_projects_identity_point() {
        let mut gte = Gte::new();
        set_identity_rt(&mut gte);
        gte.c[5] = 0;
        gte.c[6] = 0;
        gte.c[7] = 0;
        gte.c[24] = 0x100; // OFX
        gte.c[25] = 0x80; // OFY
        gte.c[26] = 0x100; // H
        load_v0(&mut gte, 40, 20, 0x100);
        // RTPS: sf=0 → shift 12
        gte.command(0x01);
        // 屏幕坐标 = OFX + x = 0x100 + 40, OFY + y = 0x80 + 20
        assert_eq!(gte.d[14] & 0xFFFF, 0x128);
        assert_eq!(gte.d[14] >> 16, 0x94);
        assert_eq!(gte.d[19], 0x100); // SZ3
        // IR1 = 40
        assert_eq!(gte.d[9] as i16, 40);
    }

    #[test]
    fn nclip_returns_twice_area() {
        let mut gte = Gte::new();
        let pack = |x: u32, y: u32| x | (y << 16);
        gte.d[12] = pack(0, 0);
        gte.d[13] = pack(10, 0);
        gte.d[14] = pack(0, 10);
        gte.command(0x06);
        assert_eq!(gte.d[24] as i32, 100);
    }

    #[test]
    fn avsz3_averages_sz() {
        let mut gte = Gte::new();
        gte.d[17] = 100;
        gte.d[18] = 200;
        gte.d[19] = 300;
        gte.c[29] = 0x1000; // ZSF3 = 1.0
        gte.command(0x2D);
        assert_eq!(gte.d[7], 600);
    }

    #[test]
    fn mvmva_translation_uses_rt() {
        let mut gte = Gte::new();
        set_identity_rt(&mut gte);
        gte.c[5] = 10;
        gte.c[6] = 20;
        gte.c[7] = 30;
        load_v0(&mut gte, 1, 2, 3);
        // MVMVA: sf=0, mx=0, v=0, cv=0
        gte.command(0x12);
        assert_eq!(gte.d[9] as i16, 11);
        assert_eq!(gte.d[10] as i16, 22);
        assert_eq!(gte.d[11] as i16, 33);
    }

    #[test]
    fn sqr_squares_ir() {
        let mut gte = Gte::new();
        gte.d[9] = 0x1000;
        gte.d[10] = 0x0800;
        gte.d[11] = 0x0400;
        gte.command(0x28);
        assert_eq!(gte.d[9] as i16, 0x1000);
        assert_eq!(gte.d[10] as i16, 0x0400);
        assert_eq!(gte.d[11] as i16, 0x0100);
    }
}
