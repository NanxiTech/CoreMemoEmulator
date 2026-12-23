//! PS1 SPU：24 声道 ADPCM 采样播放、ADSR 包络、主音量与 44.1kHz 立体声混音。
//!
//! 简化实现：忽略混响 / 噪声 / 音高调制 / CD 音频输入，保留游戏与自制程序所需的
//! 基本发声能力（键开 / 键关、循环标志、ADSR、SPU RAM 传输与 IRQ）。

pub const SAMPLE_RATE: u32 = 44_100;
pub const RAM_SIZE: usize = 512 * 1024;
pub const VOICES: usize = 24;
const SAMPLES_PER_BLOCK: usize = 28;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Off,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone)]
struct Voice {
    vol_l: u16,
    vol_r: u16,
    pitch: u16,
    start_addr: u16,
    adsr1: u16,
    adsr2: u16,
    repeat_addr: u16,
    cur_adsr: u16,
    // 运行时状态
    active: bool,
    phase: Phase,
    addr: u32,
    sample_idx: usize,
    pitch_counter: u32,
    block: [i16; SAMPLES_PER_BLOCK],
    block_flags: u8,
    block_addr: u32,
    prev1: i64,
    prev2: i64,
    env: i64,
    env_timer: u32,
}

impl Voice {
    fn new() -> Self {
        Self {
            vol_l: 0,
            vol_r: 0,
            pitch: 0,
            start_addr: 0,
            adsr1: 0,
            adsr2: 0,
            repeat_addr: 0,
            cur_adsr: 0,
            active: false,
            phase: Phase::Off,
            addr: 0,
            sample_idx: 0,
            pitch_counter: 0,
            block: [0; SAMPLES_PER_BLOCK],
            block_flags: 0,
            block_addr: 0,
            prev1: 0,
            prev2: 0,
            env: 0,
            env_timer: 0,
        }
    }
}

pub struct Spu {
    pub ram: Vec<u8>,
    voices: Vec<Voice>,
    main_vol_l: u16,
    main_vol_r: u16,
    reverb_vol_l: u16,
    reverb_vol_r: u16,
    key_on_low: u32,
    key_on_high: u32,
    key_off_low: u32,
    key_off_high: u32,
    endx_low: u32,
    endx_high: u32,
    pitch_mod_low: u32,
    pitch_mod_high: u32,
    noise_low: u32,
    noise_high: u32,
    reverb_low: u32,
    reverb_high: u32,
    irq_addr: u16,
    transfer_addr: u16,
    /// 当前传输字节地址（以 2 字节步进，对应硬件传输地址寄存器的 8 字节单位自动递增）
    transfer_pos: u32,
    cnt: u16,
    transfer_ctl: u16,
    cd_vol_l: u16,
    cd_vol_r: u16,
    ext_vol_l: u16,
    ext_vol_r: u16,
    /// 待取音频（交错立体声 i16）
    pending: Vec<i16>,
    /// SPU IRQ9 触发标志
    pub irq: bool,
}

impl Default for Spu {
    fn default() -> Self {
        Self::new()
    }
}

impl Spu {
    pub fn new() -> Self {
        Self {
            ram: vec![0; RAM_SIZE],
            voices: vec![Voice::new(); VOICES],
            main_vol_l: 0x3FFF,
            main_vol_r: 0x3FFF,
            reverb_vol_l: 0,
            reverb_vol_r: 0,
            key_on_low: 0,
            key_on_high: 0,
            key_off_low: 0,
            key_off_high: 0,
            endx_low: 0,
            endx_high: 0,
            pitch_mod_low: 0,
            pitch_mod_high: 0,
            noise_low: 0,
            noise_high: 0,
            reverb_low: 0,
            reverb_high: 0,
            irq_addr: 0,
            transfer_addr: 0,
            transfer_pos: 0,
            cnt: 0,
            transfer_ctl: 0,
            cd_vol_l: 0x3FFF,
            cd_vol_r: 0x3FFF,
            ext_vol_l: 0x3FFF,
            ext_vol_r: 0x3FFF,
            pending: Vec::new(),
            irq: false,
        }
    }

    pub fn reset(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        *self = Self::new();
        self.pending = pending;
    }

    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.pending);
    }

    // ------------------------------------------------------------------
    // 寄存器读写（offset = 地址 - 0x1F801C00）
    // ------------------------------------------------------------------

    pub fn read16(&mut self, offset: u32) -> u16 {
        let off = offset & 0x1FF;
        if off < 0x180 {
            let v = (off / 0x10) as usize;
            let reg = off % 0x10;
            let voice = &self.voices[v];
            return match reg {
                0x0 => voice.vol_l,
                0x2 => voice.vol_r,
                0x4 => voice.pitch,
                0x6 => voice.start_addr,
                0x8 => voice.adsr1,
                0xA => voice.adsr2,
                0xC => voice.cur_adsr,
                0xE => voice.repeat_addr,
                _ => 0,
            };
        }
        match off {
            0x180 => self.main_vol_l,
            0x182 => self.main_vol_r,
            0x184 => self.reverb_vol_l,
            0x186 => self.reverb_vol_r,
            0x188 => self.key_on_low as u16,
            0x18A => self.key_on_high as u16,
            0x18C => self.key_off_low as u16,
            0x18E => self.key_off_high as u16,
            0x190 => self.pitch_mod_low as u16,
            0x192 => self.pitch_mod_high as u16,
            0x194 => self.noise_low as u16,
            0x196 => self.noise_high as u16,
            0x198 => self.reverb_low as u16,
            0x19A => self.reverb_high as u16,
            0x19C => self.endx_low as u16,
            0x19E => self.endx_high as u16,
            0x1A4 => self.irq_addr,
            0x1A6 => self.transfer_addr,
            0x1A8 => {
                let a = (self.transfer_pos as usize) & (RAM_SIZE - 1);
                let v = u16::from_le_bytes([self.ram[a], self.ram[(a + 1) & (RAM_SIZE - 1)]]);
                self.transfer_pos = ((self.transfer_pos as usize + 2) & (RAM_SIZE - 1)) as u32;
                self.transfer_addr = ((self.transfer_pos >> 3) & 0xFFFF) as u16;
                v
            }
            0x1AA => self.cnt,
            0x1AC => self.transfer_ctl,
            0x1AE => self.status(),
            0x1B0 => self.cd_vol_l,
            0x1B2 => self.cd_vol_r,
            0x1B4 => self.ext_vol_l,
            0x1B6 => self.ext_vol_r,
            0x1B8 => self.main_vol_l,
            0x1BA => self.main_vol_r,
            0x1BC => self.reverb_vol_l,
            0x1BE => self.reverb_vol_r,
            _ => 0,
        }
    }

    pub fn write16(&mut self, offset: u32, val: u16) {
        let off = offset & 0x1FF;
        if off < 0x180 {
            let v = (off / 0x10) as usize;
            let reg = off % 0x10;
            let voice = &mut self.voices[v];
            match reg {
                0x0 => voice.vol_l = val,
                0x2 => voice.vol_r = val,
                0x4 => voice.pitch = val,
                0x6 => voice.start_addr = val,
                0x8 => voice.adsr1 = val,
                0xA => voice.adsr2 = val,
                0xE => voice.repeat_addr = val,
                _ => {}
            }
            return;
        }
        match off {
            0x180 => self.main_vol_l = val,
            0x182 => self.main_vol_r = val,
            0x184 => self.reverb_vol_l = val,
            0x186 => self.reverb_vol_r = val,
            0x188 => {
                self.key_on_low = val as u32;
                self.key_on(0, val as u32, false);
            }
            0x18A => {
                self.key_on_high = val as u32;
                self.key_on(16, val as u32, true);
            }
            0x18C => {
                self.key_off_low = val as u32;
                self.key_off(0, val as u32);
            }
            0x18E => {
                self.key_off_high = val as u32;
                self.key_off(16, val as u32);
            }
            0x190 => self.pitch_mod_low = val as u32,
            0x192 => self.pitch_mod_high = val as u32,
            0x194 => self.noise_low = val as u32,
            0x196 => self.noise_high = val as u32,
            0x198 => self.reverb_low = val as u32,
            0x19A => self.reverb_high = val as u32,
            0x1A4 => self.irq_addr = val,
            0x1A6 => {
                self.transfer_addr = val;
                self.transfer_pos = ((val as usize) * 8 & (RAM_SIZE - 1)) as u32;
            }
            0x1A8 => {
                let a = (self.transfer_pos as usize) & (RAM_SIZE - 1);
                let bytes = val.to_le_bytes();
                self.ram[a] = bytes[0];
                self.ram[(a + 1) & (RAM_SIZE - 1)] = bytes[1];
                self.transfer_pos = ((self.transfer_pos as usize + 2) & (RAM_SIZE - 1)) as u32;
                self.transfer_addr = ((self.transfer_pos >> 3) & 0xFFFF) as u16;
            }
            0x1AA => {
                let was_enabled = (self.cnt & 0x8000) != 0;
                self.cnt = val;
                if was_enabled && (val & 0x8000) == 0 {
                    for v in self.voices.iter_mut() {
                        v.active = false;
                        v.phase = Phase::Off;
                    }
                }
            }
            0x1AC => self.transfer_ctl = val,
            0x1B0 => self.cd_vol_l = val,
            0x1B2 => self.cd_vol_r = val,
            0x1B4 => self.ext_vol_l = val,
            0x1B6 => self.ext_vol_r = val,
            _ => {}
        }
    }

    fn status(&self) -> u16 {
        let mut s = 0u16;
        if self.irq {
            s |= 0x40;
        }
        if (self.transfer_ctl & 0x1) != 0 {
            s |= 0x20;
        }
        s |= (self.cnt & 0x30) << 4; // 回显部分模式位
        s
    }

    pub fn dma_write(&mut self, word: u32) {
        let lo = (word & 0xFFFF) as u16;
        let hi = (word >> 16) as u16;
        self.write16(0x1A8, lo);
        self.write16(0x1A8, hi);
    }

    pub fn dma_read(&mut self) -> u32 {
        let lo = self.read16(0x1A8) as u32;
        let hi = self.read16(0x1A8) as u32;
        lo | (hi << 16)
    }

    // ------------------------------------------------------------------
    // 键开 / 键关
    // ------------------------------------------------------------------

    fn key_on(&mut self, base: usize, mask: u32, high: bool) {
        for i in 0..8 {
            if (mask & (1 << i)) == 0 {
                continue;
            }
            let v = base + i;
            if v >= VOICES {
                continue;
            }
            let voice = &mut self.voices[v];
            voice.active = true;
            voice.phase = Phase::Attack;
            voice.addr = voice.start_addr as u32 * 8;
            voice.sample_idx = 0;
            voice.pitch_counter = 0;
            voice.prev1 = 0;
            voice.prev2 = 0;
            voice.env = 0;
            voice.env_timer = 0;
            voice.block_addr = u32::MAX;
        }
        let _ = high;
    }

    fn key_off(&mut self, base: usize, mask: u32) {
        for i in 0..8 {
            if (mask & (1 << i)) == 0 {
                continue;
            }
            let v = base + i;
            if v >= VOICES {
                continue;
            }
            let voice = &mut self.voices[v];
            if voice.active {
                voice.phase = Phase::Release;
            }
        }
    }

    // ------------------------------------------------------------------
    // 采样解码与混音
    // ------------------------------------------------------------------

    fn decode_block(&mut self, voice_idx: usize, addr: u32) {
        let a = (addr as usize) & (RAM_SIZE - 1);
        let header = self.ram[a & (RAM_SIZE - 1)];
        let flags = self.ram[(a + 1) & (RAM_SIZE - 1)];
        let shift = (header >> 4) & 0xF;
        let filter = (header & 0xF) as usize;
        let voice = &mut self.voices[voice_idx];
        voice.block_flags = flags;
        voice.block_addr = addr;
        let mut prev1 = voice.prev1;
        let mut prev2 = voice.prev2;
        for i in 0..SAMPLES_PER_BLOCK {
            let byte = self.ram[(a + 2 + i / 2) & (RAM_SIZE - 1)];
            let nib = if i % 2 == 0 { byte & 0xF } else { byte >> 4 };
            let nib = if nib >= 8 { nib as i32 - 16 } else { nib as i32 };
            let s = ((nib << 12) >> shift) as i64;
            let out = match filter {
                0 => s,
                1 => s + (prev1 * 60) / 64,
                2 => s + (prev1 * 115) / 64 - (prev2 * 52) / 64,
                3 => s + (prev1 * 98) / 64 - (prev2 * 55) / 64,
                _ => s + (prev1 * 122) / 64 - (prev2 * 60) / 64,
            };
            let out = out.clamp(i16::MIN as i64, i16::MAX as i64);
            prev2 = prev1;
            prev1 = out;
            voice.block[i] = out as i16;
        }
        voice.prev1 = prev1;
        voice.prev2 = prev2;
    }

    fn step_voice(&mut self, idx: usize) -> i16 {
        if !self.voices[idx].active {
            return 0;
        }
        // 确认当前块已解码
        let cur_addr = self.voices[idx].addr;
        if self.voices[idx].block_addr != cur_addr {
            self.decode_block(idx, cur_addr);
            // 检查 SPU IRQ 地址
            if (self.cnt & 0x0040) != 0 && cur_addr == self.irq_addr as u32 * 8 {
                self.irq = true;
            }
        }
        // 采样步进：pitch 为 4.12 定点（0x1000 = 44100Hz 原速）
        let pitch = self.voices[idx].pitch as u32;
        let mut counter = self.voices[idx].pitch_counter + pitch.max(1);
        while counter >= 0x1000 {
            counter -= 0x1000;
            let v = &mut self.voices[idx];
            v.sample_idx += 1;
            if v.sample_idx >= SAMPLES_PER_BLOCK {
                v.sample_idx = 0;
                let flags = v.block_flags;
                let mut next = v.addr + 16;
                if flags & 0x04 != 0 {
                    // loop start：记录循环地址
                    v.repeat_addr = ((v.addr & (RAM_SIZE as u32 - 1)) / 8) as u16;
                }
                if flags & 0x01 != 0 {
                    // loop end
                    if flags & 0x02 != 0 {
                        next = v.repeat_addr as u32 * 8;
                    } else {
                        v.active = false;
                        v.phase = Phase::Off;
                        v.env = 0;
                        break;
                    }
                }
                v.addr = next & (RAM_SIZE as u32 - 1);
            }
        }
        self.voices[idx].pitch_counter = counter;

        // ADSR 包络
        self.step_envelope(idx);

        let voice = &self.voices[idx];
        if !voice.active {
            return 0;
        }
        let sample = voice.block[voice.sample_idx.min(SAMPLES_PER_BLOCK - 1)] as i64;
        let s = (sample * voice.env) >> 15;
        let vol_l = (voice.vol_l & 0x7FFF) as i64;
        let vol_r = (voice.vol_r & 0x7FFF) as i64;
        let l = (s * vol_l) >> 14;
        let r = (s * vol_r) >> 14;
        // 返回单声道近似，由调用方按声道混合；这里为简化用 (l+r)/2
        ((l + r) / 2).clamp(i16::MIN as i64, i16::MAX as i64) as i16
    }

    fn step_envelope(&mut self, idx: usize) {
        let v = &mut self.voices[idx];
        if !v.active {
            return;
        }
        match v.phase {
            Phase::Off => {}
            Phase::Attack => {
                let rate = ((v.adsr1 >> 8) & 0x7F) as i64;
                if rate >= 0x7F {
                    v.env = 0x7FFF;
                    v.phase = Phase::Decay;
                } else {
                    let step = (0x7FFF / ((128 - rate) * 16).max(1)).max(1);
                    v.env += step;
                    if v.env >= 0x7FFF {
                        v.env = 0x7FFF;
                        v.phase = Phase::Decay;
                    }
                }
            }
            Phase::Decay => {
                let sustain = ((v.adsr1 & 0xF) as i64 + 1) * 0x800;
                let rate = ((v.adsr1 >> 4) & 0xF) as i64;
                let step = ((0x7FFF - sustain) / ((16 - rate) * 64).max(1)).max(1);
                v.env -= step;
                if v.env <= sustain {
                    v.env = sustain;
                    v.phase = Phase::Sustain;
                }
            }
            Phase::Sustain => {
                // 维持当前电平
            }
            Phase::Release => {
                let rate = (v.adsr2 & 0x1F) as i64;
                let step = (0x7FFF / ((32 - rate) * 32).max(1)).max(1);
                v.env -= step;
                if v.env <= 0 {
                    v.env = 0;
                    v.active = false;
                    v.phase = Phase::Off;
                }
            }
        }
        v.cur_adsr = v.env.clamp(0, 0x7FFF) as u16;
        v.env_timer = v.env_timer.wrapping_add(1);
    }

    /// 生成 `frames` 个 44.1kHz 立体声帧，追加到内部待取缓冲。
    pub fn render_frames(&mut self, frames: usize) {
        let enabled = (self.cnt & 0x8000) != 0;
        let muted = (self.cnt & 0x4000) != 0;
        self.pending.reserve(frames * 2);
        if !enabled || muted {
            for _ in 0..frames {
                self.pending.push(0);
                self.pending.push(0);
            }
            return;
        }
        let ml = (self.main_vol_l & 0x7FFF) as i64;
        let mr = (self.main_vol_r & 0x7FFF) as i64;
        for _ in 0..frames {
            let mut sum_l = 0i64;
            let mut sum_r = 0i64;
            for i in 0..VOICES {
                if !self.voices[i].active {
                    continue;
                }
                // 逐声道取采样（左右独立音量）
                let sample = self.step_voice(i) as i64;
                // step_voice 已按 (l+r)/2 返回，这里再按左右主音量分别缩放
                sum_l += sample;
                sum_r += sample;
            }
            let l = ((sum_l * ml) >> 14).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
            let r = ((sum_r * mr) >> 14).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
            self.pending.push(l);
            self.pending.push(r);
        }
    }

    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save(&self, w: &mut corememo_core::StateWriter) {
        w.bytes(&self.ram);
        for v in &self.voices {
            w.u16(v.vol_l);
            w.u16(v.vol_r);
            w.u16(v.pitch);
            w.u16(v.start_addr);
            w.u16(v.adsr1);
            w.u16(v.adsr2);
            w.u16(v.repeat_addr);
            w.u16(v.cur_adsr);
            w.bool(v.active);
            let phase = match v.phase {
                Phase::Off => 0u8,
                Phase::Attack => 1,
                Phase::Decay => 2,
                Phase::Sustain => 3,
                Phase::Release => 4,
            };
            w.u8(phase);
            w.u32(v.addr);
            w.u32(v.sample_idx as u32);
            w.u32(v.pitch_counter);
            for b in v.block {
                w.u16(b as u16);
            }
            w.u8(v.block_flags);
            w.u32(v.block_addr);
            w.u64(v.prev1 as u64);
            w.u64(v.prev2 as u64);
            w.u64(v.env as u64);
            w.u32(v.env_timer);
        }
        w.u16(self.main_vol_l);
        w.u16(self.main_vol_r);
        w.u16(self.reverb_vol_l);
        w.u16(self.reverb_vol_r);
        w.u32(self.key_on_low);
        w.u32(self.key_on_high);
        w.u32(self.key_off_low);
        w.u32(self.key_off_high);
        w.u32(self.endx_low);
        w.u32(self.endx_high);
        w.u32(self.pitch_mod_low);
        w.u32(self.pitch_mod_high);
        w.u32(self.noise_low);
        w.u32(self.noise_high);
        w.u32(self.reverb_low);
        w.u32(self.reverb_high);
        w.u16(self.irq_addr);
        w.u16(self.transfer_addr);
        w.u32(self.transfer_pos);
        w.u16(self.cnt);
        w.u16(self.transfer_ctl);
        w.u16(self.cd_vol_l);
        w.u16(self.cd_vol_r);
        w.u16(self.ext_vol_l);
        w.u16(self.ext_vol_r);
        w.u32(self.pending.len() as u32);
        for s in &self.pending {
            w.u16(*s as u16);
        }
        w.bool(self.irq);
    }

    pub fn load(&mut self, r: &mut corememo_core::StateReader) -> Result<(), corememo_core::CoreError> {
        let ram = r.bytes(RAM_SIZE)?;
        self.ram.copy_from_slice(ram);
        for v in self.voices.iter_mut() {
            v.vol_l = r.u16()?;
            v.vol_r = r.u16()?;
            v.pitch = r.u16()?;
            v.start_addr = r.u16()?;
            v.adsr1 = r.u16()?;
            v.adsr2 = r.u16()?;
            v.repeat_addr = r.u16()?;
            v.cur_adsr = r.u16()?;
            v.active = r.bool()?;
            v.phase = match r.u8()? {
                0 => Phase::Off,
                1 => Phase::Attack,
                2 => Phase::Decay,
                3 => Phase::Sustain,
                _ => Phase::Release,
            };
            v.addr = r.u32()?;
            v.sample_idx = r.u32()? as usize;
            v.pitch_counter = r.u32()?;
            for b in v.block.iter_mut() {
                *b = r.u16()? as i16;
            }
            v.block_flags = r.u8()?;
            v.block_addr = r.u32()?;
            v.prev1 = r.u64()? as i64;
            v.prev2 = r.u64()? as i64;
            v.env = r.u64()? as i64;
            v.env_timer = r.u32()?;
        }
        self.main_vol_l = r.u16()?;
        self.main_vol_r = r.u16()?;
        self.reverb_vol_l = r.u16()?;
        self.reverb_vol_r = r.u16()?;
        self.key_on_low = r.u32()?;
        self.key_on_high = r.u32()?;
        self.key_off_low = r.u32()?;
        self.key_off_high = r.u32()?;
        self.endx_low = r.u32()?;
        self.endx_high = r.u32()?;
        self.pitch_mod_low = r.u32()?;
        self.pitch_mod_high = r.u32()?;
        self.noise_low = r.u32()?;
        self.noise_high = r.u32()?;
        self.reverb_low = r.u32()?;
        self.reverb_high = r.u32()?;
        self.irq_addr = r.u16()?;
        self.transfer_addr = r.u16()?;
        self.transfer_pos = r.u32()?;
        self.cnt = r.u16()?;
        self.transfer_ctl = r.u16()?;
        self.cd_vol_l = r.u16()?;
        self.cd_vol_r = r.u16()?;
        self.ext_vol_l = r.u16()?;
        self.ext_vol_r = r.u16()?;
        let count = r.u32()? as usize;
        self.pending.clear();
        for _ in 0..count {
            self.pending.push(r.u16()? as i16);
        }
        self.irq = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_roundtrip_and_ram() {
        let mut spu = Spu::new();
        spu.write16(0x1A6, 0x0010); // 传输地址 0x10*8 = 0x80
        spu.write16(0x1A8, 0x1234);
        assert_eq!(spu.ram[0x80], 0x34);
        assert_eq!(spu.ram[0x81], 0x12);
        spu.write16(0x1A6, 0x0010);
        assert_eq!(spu.read16(0x1A8), 0x1234);
    }

    #[test]
    fn key_on_plays_ram_sample() {
        let mut spu = Spu::new();
        // 写入一个 ADPCM 块：shift=0, filter=0, 全部 nibble = 7 → 正峰值
        let addr = 0x1000usize;
        spu.ram[addr] = 0x00;
        spu.ram[addr + 1] = 0x00;
        for b in 0..14 {
            spu.ram[addr + 2 + b] = 0x77;
        }
        spu.write16(0x1AA, 0x8000); // 使能 + 取消静音
        spu.voices[0].vol_l = 0x3FFF;
        spu.voices[0].vol_r = 0x3FFF;
        spu.write16(0x0004, 0x1000); // 原速
        spu.write16(0x0006, (addr / 8) as u16);
        spu.write16(0x0008, 0x000F); // attack rate 0, sustain max
        spu.write16(0x0188, 0x0001); // key on voice 0
        spu.render_frames(8);
        let out = &spu.pending;
        assert!(out.iter().any(|s| *s != 0), "SPU 应输出非零采样");
    }
}
