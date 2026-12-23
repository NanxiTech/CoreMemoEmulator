//! 2A03 的 APU：两个脉冲声道、三角、噪声、DMC，以及帧计数器。
//!
//! 输出为 48 kHz 单声道（左右声道相同）16 位 PCM。混音采用 NESDev 推荐的非线性近似公式，
//! 并加了一级一阶高通滤波去除直流分量。

use corememo_core::{CoreError, StateReader, StateWriter};

pub const SAMPLE_RATE: u32 = 48_000;
const CPU_FREQ: f64 = 1_789_773.0;

const LENGTH_TABLE: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];

const DUTY_TABLE: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 1, 0, 0, 0],
    [1, 0, 0, 1, 1, 1, 1, 1],
];

/// 噪声定时器（APU 周期 = 2 CPU 周期）。
const NOISE_PERIODS: [u16; 16] = [
    2, 4, 8, 16, 32, 48, 64, 80, 101, 127, 190, 254, 381, 508, 1017, 2034,
];

/// DMC 取样率对应的 CPU 周期数。
const DMC_RATES: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

#[derive(Clone, Default)]
struct Envelope {
    start: bool,
    divider: u8,
    decay: u8,
    loop_flag: bool,
    constant: bool,
    period: u8,
}

impl Envelope {
    fn write(&mut self, val: u8) {
        self.loop_flag = val & 0x20 != 0;
        self.constant = val & 0x10 != 0;
        self.period = val & 0x0F;
    }

    fn clock(&mut self) {
        if self.start {
            self.start = false;
            self.decay = 15;
            self.divider = self.period;
        } else if self.divider == 0 {
            self.divider = self.period;
            if self.decay > 0 {
                self.decay -= 1;
            } else if self.loop_flag {
                self.decay = 15;
            }
        } else {
            self.divider -= 1;
        }
    }

    fn volume(&self) -> u8 {
        if self.constant {
            self.period
        } else {
            self.decay
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.start);
        w.u8(self.divider);
        w.u8(self.decay);
        w.bool(self.loop_flag);
        w.bool(self.constant);
        w.u8(self.period);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.start = r.bool()?;
        self.divider = r.u8()?;
        self.decay = r.u8()?;
        self.loop_flag = r.bool()?;
        self.constant = r.bool()?;
        self.period = r.u8()?;
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Sweep {
    enabled: bool,
    period: u8,
    negate: bool,
    shift: u8,
    reload: bool,
    divider: u8,
}

impl Sweep {
    fn write(&mut self, val: u8) {
        self.enabled = val & 0x80 != 0;
        self.period = (val >> 4) & 0x07;
        self.negate = val & 0x08 != 0;
        self.shift = val & 0x07;
        self.reload = true;
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.u8(self.period);
        w.bool(self.negate);
        w.u8(self.shift);
        w.bool(self.reload);
        w.u8(self.divider);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.enabled = r.bool()?;
        self.period = r.u8()?;
        self.negate = r.bool()?;
        self.shift = r.u8()?;
        self.reload = r.bool()?;
        self.divider = r.u8()?;
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Pulse {
    enabled: bool,
    is_pulse1: bool,
    duty: u8,
    duty_step: u8,
    length: u8,
    timer: u16,
    period: u16,
    envelope: Envelope,
    sweep: Sweep,
}

impl Pulse {
    fn write(&mut self, reg: u16, val: u8) {
        match reg & 3 {
            0 => {
                self.duty = val >> 6;
                self.envelope.write(val);
            }
            1 => self.sweep.write(val),
            2 => self.period = (self.period & 0x0700) | val as u16,
            _ => {
                self.period = (self.period & 0x00FF) | (((val & 0x07) as u16) << 8);
                self.length = LENGTH_TABLE[((val >> 3) & 0x1F) as usize];
                self.envelope.start = true;
                self.duty_step = 0;
            }
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.period;
            self.duty_step = (self.duty_step + 1) & 0x07;
        } else {
            self.timer -= 1;
        }
    }

    fn clock_quarter(&mut self) {
        self.envelope.clock();
    }

    fn clock_half(&mut self) {
        if !self.envelope.loop_flag && self.length > 0 {
            self.length -= 1;
        }
        if self.sweep.divider == 0 && self.sweep.enabled && self.sweep.shift > 0 {
            let change = self.period >> self.sweep.shift;
            if self.sweep.negate {
                let delta = change + if self.is_pulse1 { 1 } else { 0 };
                self.period = self.period.saturating_sub(delta);
            } else if self.period + change <= 0x07FF {
                self.period += change;
            }
        }
        if self.sweep.divider == 0 || self.sweep.reload {
            self.sweep.divider = self.sweep.period;
            self.sweep.reload = false;
        } else {
            self.sweep.divider -= 1;
        }
    }

    fn muted(&self) -> bool {
        if self.period < 8 {
            return true;
        }
        let change = self.period >> self.sweep.shift;
        if self.sweep.negate {
            false
        } else {
            self.period + change > 0x07FF
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled || self.length == 0 || self.muted() {
            return 0;
        }
        if DUTY_TABLE[(self.duty & 3) as usize][(self.duty_step & 7) as usize] != 0 {
            self.envelope.volume()
        } else {
            0
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.is_pulse1);
        w.u8(self.duty);
        w.u8(self.duty_step);
        w.u8(self.length);
        w.u16(self.timer);
        w.u16(self.period);
        self.envelope.save(w);
        self.sweep.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.enabled = r.bool()?;
        self.is_pulse1 = r.bool()?;
        self.duty = r.u8()?;
        self.duty_step = r.u8()?;
        self.length = r.u8()?;
        self.timer = r.u16()?;
        self.period = r.u16()?;
        self.envelope.load(r)?;
        self.sweep.load(r)?;
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Triangle {
    enabled: bool,
    control: bool,
    linear_reload_value: u8,
    linear_counter: u8,
    linear_reload: bool,
    length: u8,
    timer: u16,
    period: u16,
    seq_pos: u8,
}

impl Triangle {
    fn write(&mut self, reg: u16, val: u8) {
        match reg & 3 {
            0 => {
                self.control = val & 0x80 != 0;
                self.linear_reload_value = val & 0x7F;
            }
            2 => self.period = (self.period & 0x0700) | val as u16,
            3 => {
                self.period = (self.period & 0x00FF) | (((val & 0x07) as u16) << 8);
                self.length = LENGTH_TABLE[((val >> 3) & 0x1F) as usize];
                self.linear_reload = true;
            }
            _ => {}
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.period;
            self.seq_pos = (self.seq_pos + 1) & 31;
        } else {
            self.timer -= 1;
        }
    }

    fn clock_quarter(&mut self) {
        if self.linear_reload {
            self.linear_counter = self.linear_reload_value;
        } else if self.linear_counter > 0 {
            self.linear_counter -= 1;
        }
        if !self.control {
            self.linear_reload = false;
        }
    }

    fn clock_half(&mut self) {
        if !self.control && self.length > 0 {
            self.length -= 1;
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled || self.length == 0 || self.linear_counter == 0 {
            return 0;
        }
        let pos = self.seq_pos & 31;
        if pos < 16 {
            15 - pos
        } else {
            pos - 16
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.control);
        w.u8(self.linear_reload_value);
        w.u8(self.linear_counter);
        w.bool(self.linear_reload);
        w.u8(self.length);
        w.u16(self.timer);
        w.u16(self.period);
        w.u8(self.seq_pos);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.enabled = r.bool()?;
        self.control = r.bool()?;
        self.linear_reload_value = r.u8()?;
        self.linear_counter = r.u8()?;
        self.linear_reload = r.bool()?;
        self.length = r.u8()?;
        self.timer = r.u16()?;
        self.period = r.u16()?;
        self.seq_pos = r.u8()?;
        Ok(())
    }
}

#[derive(Clone)]
struct Noise {
    enabled: bool,
    mode: bool,
    period_index: u8,
    timer: u16,
    length: u8,
    shift_reg: u16,
    envelope: Envelope,
}

impl Default for Noise {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: false,
            period_index: 0,
            timer: 0,
            length: 0,
            shift_reg: 1,
            envelope: Envelope::default(),
        }
    }
}

impl Noise {
    fn write(&mut self, reg: u16, val: u8) {
        match reg & 3 {
            0 => self.envelope.write(val),
            2 => {
                self.mode = val & 0x80 != 0;
                self.period_index = val & 0x0F;
            }
            3 => {
                self.length = LENGTH_TABLE[((val >> 3) & 0x1F) as usize];
                self.envelope.start = true;
            }
            _ => {}
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = NOISE_PERIODS[(self.period_index & 0x0F) as usize];
            let tap = if self.mode { 6 } else { 1 };
            let feedback = (self.shift_reg & 1) ^ ((self.shift_reg >> tap) & 1);
            self.shift_reg = (self.shift_reg >> 1) | (feedback << 14);
        } else {
            self.timer -= 1;
        }
    }

    fn clock_quarter(&mut self) {
        self.envelope.clock();
    }

    fn clock_half(&mut self) {
        if !self.envelope.loop_flag && self.length > 0 {
            self.length -= 1;
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled || self.length == 0 || self.shift_reg & 1 != 0 {
            0
        } else {
            self.envelope.volume()
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.mode);
        w.u8(self.period_index);
        w.u16(self.timer);
        w.u8(self.length);
        w.u16(self.shift_reg);
        self.envelope.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.enabled = r.bool()?;
        self.mode = r.bool()?;
        self.period_index = r.u8()?;
        self.timer = r.u16()?;
        self.length = r.u8()?;
        self.shift_reg = r.u16()?;
        self.envelope.load(r)?;
        Ok(())
    }
}

#[derive(Clone)]
struct Dmc {
    enabled: bool,
    irq_enable: bool,
    loop_flag: bool,
    rate_index: u8,
    timer: u16,
    sample_addr: u16,
    sample_len: u16,
    current_addr: u16,
    bytes_remaining: u16,
    sample_buffer: u8,
    sample_buffer_full: bool,
    fetch_pending: bool,
    bits_remaining: u8,
    shift: u8,
    silence: bool,
    output: u8,
    irq_pending: bool,
}

impl Default for Dmc {
    fn default() -> Self {
        Self {
            enabled: false,
            irq_enable: false,
            loop_flag: false,
            rate_index: 0,
            timer: 0,
            sample_addr: 0xC000,
            sample_len: 0,
            current_addr: 0xC000,
            bytes_remaining: 0,
            sample_buffer: 0,
            sample_buffer_full: false,
            fetch_pending: false,
            bits_remaining: 8,
            shift: 0,
            silence: true,
            output: 0,
            irq_pending: false,
        }
    }
}

impl Dmc {
    fn write(&mut self, reg: u16, val: u8) {
        match reg & 3 {
            0 => {
                self.irq_enable = val & 0x80 != 0;
                self.loop_flag = val & 0x40 != 0;
                self.rate_index = val & 0x0F;
                if !self.irq_enable {
                    self.irq_pending = false;
                }
            }
            1 => self.output = val & 0x7F,
            2 => self.sample_addr = 0xC000 | ((val as u16) << 6),
            _ => self.sample_len = ((val as u16) << 4) + 1,
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = DMC_RATES[(self.rate_index & 0x0F) as usize] - 1;
            self.clock_output();
        } else {
            self.timer -= 1;
        }
    }

    fn clock_output(&mut self) {
        if !self.silence {
            if self.shift & 1 != 0 {
                if self.output <= 125 {
                    self.output += 2;
                }
            } else if self.output >= 2 {
                self.output -= 2;
            }
        }
        self.shift >>= 1;
        self.bits_remaining -= 1;
        if self.bits_remaining == 0 {
            self.bits_remaining = 8;
            if self.sample_buffer_full {
                self.shift = self.sample_buffer;
                self.sample_buffer_full = false;
                self.silence = false;
                if self.bytes_remaining > 0 {
                    self.fetch_pending = true;
                }
            } else {
                self.silence = true;
            }
        }
    }

    /// 若有待取样的字节，返回其 CPU 地址；外层从总线读取后调用 [`Dmc::fill`]。
    fn take_request(&mut self) -> Option<u16> {
        if !self.fetch_pending || self.bytes_remaining == 0 {
            self.fetch_pending = false;
            return None;
        }
        self.fetch_pending = false;
        let addr = self.current_addr;
        self.current_addr = self.current_addr.wrapping_add(1);
        if self.current_addr < 0x8000 {
            self.current_addr = 0x8000;
        }
        self.bytes_remaining -= 1;
        Some(addr)
    }

    fn fill(&mut self, byte: u8) {
        self.sample_buffer = byte;
        self.sample_buffer_full = true;
        if self.bytes_remaining == 0 {
            if self.loop_flag {
                self.current_addr = self.sample_addr;
                self.bytes_remaining = self.sample_len;
            } else if self.irq_enable {
                self.irq_pending = true;
            }
        }
    }

    fn restart_sample(&mut self) {
        self.current_addr = self.sample_addr;
        self.bytes_remaining = self.sample_len;
        if !self.sample_buffer_full {
            self.fetch_pending = true;
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.irq_enable);
        w.bool(self.loop_flag);
        w.u8(self.rate_index);
        w.u16(self.timer);
        w.u16(self.sample_addr);
        w.u16(self.sample_len);
        w.u16(self.current_addr);
        w.u16(self.bytes_remaining);
        w.u8(self.sample_buffer);
        w.bool(self.sample_buffer_full);
        w.bool(self.fetch_pending);
        w.u8(self.bits_remaining);
        w.u8(self.shift);
        w.bool(self.silence);
        w.u8(self.output);
        w.bool(self.irq_pending);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.enabled = r.bool()?;
        self.irq_enable = r.bool()?;
        self.loop_flag = r.bool()?;
        self.rate_index = r.u8()?;
        self.timer = r.u16()?;
        self.sample_addr = r.u16()?;
        self.sample_len = r.u16()?;
        self.current_addr = r.u16()?;
        self.bytes_remaining = r.u16()?;
        self.sample_buffer = r.u8()?;
        self.sample_buffer_full = r.bool()?;
        self.fetch_pending = r.bool()?;
        self.bits_remaining = r.u8()?;
        self.shift = r.u8()?;
        self.silence = r.bool()?;
        self.output = r.u8()?;
        self.irq_pending = r.bool()?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Apu {
    pulse1: Pulse,
    pulse2: Pulse,
    triangle: Triangle,
    noise: Noise,
    dmc: Dmc,
    cycle_parity: bool,
    frame_mode5: bool,
    frame_irq_inhibit: bool,
    frame_irq: bool,
    frame_cycle: u32,
    sample_accum: f64,
    hp_prev_in: f64,
    hp_prev_out: f64,
    audio: Vec<i16>,
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

impl Apu {
    pub fn new() -> Self {
        Self {
            pulse1: Pulse { is_pulse1: true, ..Default::default() },
            pulse2: Pulse { is_pulse1: false, ..Default::default() },
            triangle: Triangle::default(),
            noise: Noise::default(),
            dmc: Dmc::default(),
            cycle_parity: false,
            frame_mode5: false,
            frame_irq_inhibit: false,
            frame_irq: false,
            frame_cycle: 0,
            sample_accum: 0.0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            audio: Vec::with_capacity(4096),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    // ------------------------------------------------------------------
    // 寄存器
    // ------------------------------------------------------------------

    pub fn write_register(&mut self, addr: u16, val: u8) {
        match addr {
            0x4000..=0x4003 => self.pulse1.write(addr, val),
            0x4004..=0x4007 => self.pulse2.write(addr - 4, val),
            0x4008..=0x400B => self.triangle.write(addr - 8, val),
            0x400C..=0x400F => self.noise.write(addr - 12, val),
            0x4010..=0x4013 => self.dmc.write(addr - 0x4010, val),
            0x4015 => self.write_status(val),
            0x4017 => {
                self.frame_irq_inhibit = val & 0x40 != 0;
                self.frame_mode5 = val & 0x80 != 0;
                self.frame_cycle = 0;
                if self.frame_irq_inhibit {
                    self.frame_irq = false;
                }
                if self.frame_mode5 {
                    self.clock_quarter();
                    self.clock_half();
                }
            }
            _ => {}
        }
    }

    fn write_status(&mut self, val: u8) {
        self.pulse1.enabled = val & 0x01 != 0;
        self.pulse2.enabled = val & 0x02 != 0;
        self.triangle.enabled = val & 0x04 != 0;
        self.noise.enabled = val & 0x08 != 0;
        self.dmc.enabled = val & 0x10 != 0;
        if !self.pulse1.enabled {
            self.pulse1.length = 0;
        }
        if !self.pulse2.enabled {
            self.pulse2.length = 0;
        }
        if !self.triangle.enabled {
            self.triangle.length = 0;
        }
        if !self.noise.enabled {
            self.noise.length = 0;
        }
        if !self.dmc.enabled {
            self.dmc.bytes_remaining = 0;
        } else if self.dmc.bytes_remaining == 0 {
            self.dmc.restart_sample();
        }
        self.frame_irq = false;
        self.dmc.irq_pending = false;
    }

    pub fn read_status(&mut self) -> u8 {
        let mut r = 0u8;
        if self.pulse1.length > 0 {
            r |= 0x01;
        }
        if self.pulse2.length > 0 {
            r |= 0x02;
        }
        if self.triangle.length > 0 {
            r |= 0x04;
        }
        if self.noise.length > 0 {
            r |= 0x08;
        }
        if self.dmc.bytes_remaining > 0 {
            r |= 0x10;
        }
        if self.frame_irq {
            r |= 0x40;
        }
        if self.dmc.irq_pending {
            r |= 0x80;
        }
        self.frame_irq = false;
        r
    }

    pub fn irq_line(&self) -> bool {
        (self.frame_irq && !self.frame_irq_inhibit) || self.dmc.irq_pending
    }

    // ------------------------------------------------------------------
    // 时钟
    // ------------------------------------------------------------------

    fn clock_quarter(&mut self) {
        self.pulse1.clock_quarter();
        self.pulse2.clock_quarter();
        self.triangle.clock_quarter();
        self.noise.clock_quarter();
    }

    fn clock_half(&mut self) {
        self.pulse1.clock_half();
        self.pulse2.clock_half();
        self.triangle.clock_half();
        self.noise.clock_half();
    }

    fn clock_frame_counter(&mut self) {
        self.frame_cycle += 1;
        if !self.frame_mode5 {
            match self.frame_cycle {
                7457 | 22371 => self.clock_quarter(),
                14913 => {
                    self.clock_quarter();
                    self.clock_half();
                }
                29829 => {
                    self.clock_quarter();
                    self.clock_half();
                    if !self.frame_irq_inhibit {
                        self.frame_irq = true;
                    }
                }
                _ => {}
            }
            if self.frame_cycle >= 29830 {
                self.frame_cycle = 0;
            }
        } else {
            match self.frame_cycle {
                7457 | 22371 => self.clock_quarter(),
                14913 | 37281 => {
                    self.clock_quarter();
                    self.clock_half();
                }
                _ => {}
            }
            if self.frame_cycle >= 37282 {
                self.frame_cycle = 0;
            }
        }
    }

    /// 推进一个 CPU 周期。
    pub fn clock_cpu(&mut self) {
        // 脉冲 / 噪声定时器工作在 CPU/2
        self.cycle_parity = !self.cycle_parity;
        if !self.cycle_parity {
            self.pulse1.clock_timer();
            self.pulse2.clock_timer();
            self.noise.clock_timer();
        }
        self.triangle.clock_timer();
        self.dmc.clock_timer();
        self.clock_frame_counter();

        self.sample_accum += SAMPLE_RATE as f64;
        if self.sample_accum >= CPU_FREQ {
            self.sample_accum -= CPU_FREQ;
            self.produce_sample();
        }
    }

    fn produce_sample(&mut self) {
        let p = (self.pulse1.output() + self.pulse2.output()) as f64;
        let pulse_out = if p > 0.0 { 95.88 / (8128.0 / p + 100.0) } else { 0.0 };

        let t = self.triangle.output() as f64;
        let n = self.noise.output() as f64;
        let d = self.dmc.output as f64;
        let tnd = t / 8227.0 + n / 12241.0 + d / 22638.0;
        let tnd_out = if tnd > 0.0 { 159.79 / (1.0 / tnd + 100.0) } else { 0.0 };

        let x = pulse_out + tnd_out;
        // 一阶高通：y[n] = x[n] - x[n-1] + 0.996 * y[n-1]
        let y = x - self.hp_prev_in + 0.996 * self.hp_prev_out;
        self.hp_prev_in = x;
        self.hp_prev_out = y;

        let s = (y * 32767.0).clamp(-32768.0, 32767.0) as i16;
        self.audio.push(s);
        self.audio.push(s);
    }

    /// 处理 DMC 的取样请求（需要访问 CPU 总线）。返回是否需要继续。
    pub fn service_dmc(&mut self, mut read: impl FnMut(u16) -> u8) {
        while let Some(addr) = self.dmc.take_request() {
            let byte = read(addr);
            self.dmc.fill(byte);
        }
    }

    /// 取走并清空音频缓冲。
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.audio);
    }

    pub fn audio_pending(&self) -> usize {
        self.audio.len()
    }

    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save_state(&self, w: &mut StateWriter) {
        self.pulse1.save(w);
        self.pulse2.save(w);
        self.triangle.save(w);
        self.noise.save(w);
        self.dmc.save(w);
        w.bool(self.cycle_parity);
        w.bool(self.frame_mode5);
        w.bool(self.frame_irq_inhibit);
        w.bool(self.frame_irq);
        w.u32(self.frame_cycle);
        let bits = self.sample_accum.to_bits();
        w.u32((bits >> 32) as u32);
        w.u32(bits as u32);
        w.u32((self.hp_prev_in.to_bits() >> 32) as u32);
        w.u32(self.hp_prev_in.to_bits() as u32);
        w.u32((self.hp_prev_out.to_bits() >> 32) as u32);
        w.u32(self.hp_prev_out.to_bits() as u32);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.pulse1.load(r)?;
        self.pulse2.load(r)?;
        self.triangle.load(r)?;
        self.noise.load(r)?;
        self.dmc.load(r)?;
        self.cycle_parity = r.bool()?;
        self.frame_mode5 = r.bool()?;
        self.frame_irq_inhibit = r.bool()?;
        self.frame_irq = r.bool()?;
        self.frame_cycle = r.u32()?;
        let bits = ((r.u32()? as u64) << 32) | r.u32()? as u64;
        self.sample_accum = f64::from_bits(bits);
        let hi = r.u32()? as u64;
        let lo = r.u32()? as u64;
        self.hp_prev_in = f64::from_bits((hi << 32) | lo);
        let hi = r.u32()? as u64;
        let lo = r.u32()? as u64;
        self.hp_prev_out = f64::from_bits((hi << 32) | lo);
        self.audio.clear();
        Ok(())
    }
}
