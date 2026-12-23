//! NES 主机胶合层：CPU 总线、手柄、OAM DMA、帧循环与即时存档。

use crate::apu::Apu;
use crate::bus::Bus;
use crate::cart::Cart;
use crate::cpu::Cpu;
use crate::ppu::{Ppu, HEIGHT, WIDTH};
use corememo_core::{button, CoreError, StateReader, StateWriter};

const STATE_MAGIC: &[u8; 4] = b"CMFC";
const STATE_VERSION: u32 = 1;

/// 手柄串行读取顺序：A, B, Select, Start, Up, Down, Left, Right。
const PAD_ORDER: [u32; 8] = [
    button::A,
    button::B,
    button::SELECT,
    button::START,
    button::UP,
    button::DOWN,
    button::LEFT,
    button::RIGHT,
];

fn serialize_buttons(mask: u32) -> u8 {
    let mut r = 0u8;
    for (i, bit) in PAD_ORDER.iter().enumerate() {
        if mask & bit != 0 {
            r |= 1 << i;
        }
    }
    r
}

pub struct Nes {
    pub cpu: Cpu,
    pub ppu: Ppu,
    pub apu: Apu,
    pub cart: Cart,
    pub ram: [u8; 2048],
    pub open_bus: u8,
    pub buttons: [u32; 2],
    pub shift_regs: [u8; 2],
    pub strobe: bool,
    /// 已执行的 CPU 周期总数（用于 DMA 对齐与调试）。
    pub total_cycles: u64,
    /// 256×240 RGBA8888 帧缓冲。
    pub fb: Vec<u32>,
    /// 上一条指令最后一个周期才拉高的 NMI 需要再延迟一条指令响应（贴近 6502 的中断轮询时序）。
    nmi_defer: bool,
}

/// CPU 访问总线时的临时视图（拆分借用 `Nes` 的各个字段）。
struct NesBus<'a> {
    ram: &'a mut [u8; 2048],
    ppu: &'a mut Ppu,
    apu: &'a mut Apu,
    cart: &'a mut Cart,
    open_bus: &'a mut u8,
    buttons: &'a [u32; 2],
    shift_regs: &'a mut [u8; 2],
    strobe: &'a mut bool,
    total_cycles: &'a mut u64,
    dma_cycles: &'a mut u32,
    /// 为 true 时屏蔽本次 NMI 响应（保留 NMI 锁存，等下一轮询点响应）。
    suppress_nmi: bool,
}

impl<'a> NesBus<'a> {
    fn read_internal(&mut self, addr: u16) -> u8 {
        let v = match addr {
            0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize],
            0x2000..=0x3FFF => self.ppu.read_register(addr & 0x0007, self.cart),
            0x4015 => self.apu.read_status(),
            0x4016 => self.read_pad(0),
            0x4017 => self.read_pad(1),
            0x4000..=0x401F => *self.open_bus,
            0x4020..=0xFFFF => self.cart.cpu_read(addr),
        };
        *self.open_bus = v;
        v
    }

    fn read_pad(&mut self, i: usize) -> u8 {
        let idx = i & 1;
        let bit = if *self.strobe {
            serialize_buttons(self.buttons[idx]) & 1
        } else {
            let b = self.shift_regs[idx] & 1;
            self.shift_regs[idx] = (self.shift_regs[idx] >> 1) | 0x80;
            b
        };
        (*self.open_bus & 0xE0) | bit
    }
}

impl<'a> Bus for NesBus<'a> {
    fn read(&mut self, addr: u16) -> u8 {
        self.read_internal(addr)
    }

    fn write(&mut self, addr: u16, val: u8) {
        *self.open_bus = val;
        match addr {
            0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize] = val,
            0x2000..=0x3FFF => self.ppu.write_register(addr & 0x0007, val, self.cart),
            0x4014 => {
                // OAM DMA：读取 256 字节写入 OAM，并阻塞 CPU 513/514 个周期
                let base = (val as u16) << 8;
                let mut buf = [0u8; 256];
                for (i, b) in buf.iter_mut().enumerate() {
                    *b = self.read_internal(base | i as u16);
                }
                self.ppu.write_oam_dma(&buf);
                *self.dma_cycles += 513 + (*self.total_cycles as u32 & 1);
            }
            0x4016 => {
                // 手柄选通：写 1 复位并持续选通，写 0 锁存按键
                let strobe = val & 0x01 != 0;
                *self.strobe = strobe;
                if strobe {
                    self.shift_regs[0] = serialize_buttons(self.buttons[0]);
                    self.shift_regs[1] = serialize_buttons(self.buttons[1]);
                }
            }
            0x4000..=0x401F => self.apu.write_register(addr, val),
            0x4020..=0xFFFF => self.cart.cpu_write(addr, val),
        }
    }

    fn take_nmi(&mut self) -> bool {
        if self.suppress_nmi {
            false
        } else {
            self.ppu.take_nmi()
        }
    }

    fn irq_line(&self) -> bool {
        self.cart.irq_line() || self.apu.irq_line()
    }
}

impl Nes {
    pub fn new(cart: Cart) -> Self {
        let four = cart.four_screen;
        let mut nes = Self {
            cpu: Cpu::new(),
            ppu: Ppu::new(four),
            apu: Apu::new(),
            cart,
            ram: [0; 2048],
            open_bus: 0,
            buttons: [0; 2],
            shift_regs: [0; 2],
            strobe: false,
            total_cycles: 0,
            fb: vec![0xFF00_0000; WIDTH * HEIGHT],
            nmi_defer: false,
        };
        nes.reset();
        nes
    }

    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.ppu.reset();
        self.apu.reset();
        self.cpu = Cpu::new();
        self.open_bus = 0;
        self.shift_regs = [0; 2];
        self.strobe = false;
        self.total_cycles = 0;
        self.nmi_defer = false;
        let mut dma_cycles = 0u32;
        {
            let Self {
                cpu,
                ppu,
                apu,
                cart,
                ram,
                open_bus,
                buttons,
                shift_regs,
                strobe,
                total_cycles,
                ..
            } = self;
            let mut bus = NesBus {
                ram,
                ppu,
                apu,
                cart,
                open_bus,
                buttons,
                shift_regs,
                strobe,
                total_cycles,
                dma_cycles: &mut dma_cycles,
                suppress_nmi: false,
            };
            cpu.reset(&mut bus);
        }
    }

    fn step_cpu(&mut self) -> u32 {
        let mut dma_cycles = 0u32;
        let suppress_nmi = std::mem::take(&mut self.nmi_defer);
        let cycles = {
            let Self {
                cpu,
                ppu,
                apu,
                cart,
                ram,
                open_bus,
                buttons,
                shift_regs,
                strobe,
                total_cycles,
                ..
            } = self;
            let mut bus = NesBus {
                ram,
                ppu,
                apu,
                cart,
                open_bus,
                buttons,
                shift_regs,
                strobe,
                total_cycles,
                dma_cycles: &mut dma_cycles,
                suppress_nmi,
            };
            cpu.step(&mut bus) + dma_cycles
        };
        self.total_cycles = self.total_cycles.wrapping_add(cycles as u64);
        cycles
    }

    /// 推进一个 PPU dot，并在需要时驱动 mapper 的扫描线计数（MMC3 / MMC5 的扫描线 IRQ）。
    #[inline]
    fn clock_ppu_once(&mut self) {
        let Self { ppu, cart, fb, .. } = self;
        let pre_line = ppu.scanline;
        let pre_dot = ppu.dot;
        ppu.step(cart, fb);
        if ppu.scanline_clock_pending {
            ppu.scanline_clock_pending = false;
            let line = ppu.scanline_clock_line;
            cart.scanline_clock_at(line, ppu.rendering_enabled());
        }
        // 进入 VBlank 时结束 MMC5 的 in-frame 状态
        if pre_line == 241 && pre_dot == 1 {
            cart.set_rendering(false);
        }
    }

    /// 推进一个 CPU 周期（APU + DMC 取样 + mapper 的 CPU 周期 IRQ）。
    #[inline]
    fn clock_apu_once(&mut self) {
        let Self { apu, cart, .. } = self;
        apu.clock_cpu();
        apu.service_dmc(|addr| cart.cpu_read(addr));
        cart.clock_cpu();
    }

    /// 运行一帧。返回消耗的 CPU 周期数。
    pub fn run_frame(&mut self, buttons: &[u32; 4]) -> u32 {
        self.buttons = [buttons[0], buttons[1]];
        self.ppu.frame_complete = false;
        // 以“剩余周期”方式逐周期驱动，便于在帧边界精确停下
        let mut pending = 0u32;
        let mut instruction_cycles = 0u32;
        let mut done = 0u32;
        let mut frame_cycles = 0u32;
        loop {
            if pending == 0 {
                pending = self.step_cpu();
                instruction_cycles = pending;
                done = 0;
            }
            // 每个 CPU 周期推进 3 个 PPU dot 与 1 个 APU 周期
            let nmi_before = self.ppu.nmi_latch;
            self.clock_ppu_once();
            self.clock_ppu_once();
            self.clock_ppu_once();
            done += 1;
            if !nmi_before && self.ppu.nmi_latch && done == instruction_cycles {
                // NMI 在本条指令最后一个周期才拉高：6502 的中断轮询发生在前一个周期，
                // 因此要再执行一条指令之后才响应（否则等待 VBlank 的轮询循环会被 NMI 抢先清掉标志位）。
                self.nmi_defer = true;
            }
            self.clock_apu_once();
            pending -= 1;
            frame_cycles += 1;
            if self.ppu.frame_complete {
                self.ppu.frame_complete = false;
                break;
            }
        }
        frame_cycles
    }

    /// 调试用：执行一条 CPU 指令并同步推进 PPU / APU，返回消耗的 CPU 周期数。
    pub fn step_instruction(&mut self) -> u32 {
        let total = self.step_cpu();
        for i in 0..total {
            let nmi_before = self.ppu.nmi_latch;
            self.clock_ppu_once();
            self.clock_ppu_once();
            self.clock_ppu_once();
            if !nmi_before && self.ppu.nmi_latch && i + 1 == total {
                self.nmi_defer = true;
            }
            self.clock_apu_once();
        }
        total
    }

    /// 无副作用读取 CPU 地址空间（调试 / 测试）。
    pub fn peek_cpu(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize],
            0x6000..=0x7FFF | 0x8000..=0xFFFF => self.cart.debug_read(addr),
            _ => 0,
        }
    }

    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save_state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        w.bytes(STATE_MAGIC);
        w.u32(STATE_VERSION);
        // CPU
        w.u8(self.cpu.a);
        w.u8(self.cpu.x);
        w.u8(self.cpu.y);
        w.u8(self.cpu.sp);
        w.u16(self.cpu.pc);
        w.u8(self.cpu.p);
        w.u64(self.cpu.total_cycles);
        // 主机
        w.u64(self.total_cycles);
        w.bytes(&self.ram);
        w.u8(self.open_bus);
        w.u32(self.buttons[0]);
        w.u32(self.buttons[1]);
        w.bytes(&self.shift_regs);
        w.bool(self.strobe);
        self.ppu.save_state(&mut w);
        self.apu.save_state(&mut w);
        self.cart.save_state(&mut w);
        w.into_inner()
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let mut r = StateReader::new(data);
        if r.bytes(4)? != STATE_MAGIC {
            return Err(CoreError::InvalidState("bad magic".into()));
        }
        let version = r.u32()?;
        if version != STATE_VERSION {
            return Err(CoreError::InvalidState(format!("unsupported version {version}")));
        }
        // 先完整解析到临时值，全部成功后再写回，避免半成品状态
        let a = r.u8()?;
        let x = r.u8()?;
        let y = r.u8()?;
        let sp = r.u8()?;
        let pc = r.u16()?;
        let p = r.u8()?;
        let cpu_cycles = r.u64()?;
        let total_cycles = r.u64()?;
        let ram = r.bytes(2048)?;
        let open_bus = r.u8()?;
        let b0 = r.u32()?;
        let b1 = r.u32()?;
        let shift = r.bytes(2)?;
        let strobe = r.bool()?;

        // 对含资源的子模块先克隆再恢复，失败时保持原状态不变
        let mut ppu = self.ppu.clone();
        ppu.load_state(&mut r)?;
        let mut apu = self.apu.clone();
        apu.load_state(&mut r)?;
        let mut cart = self.cart.clone();
        cart.load_state(&mut r)?;

        self.cpu.a = a;
        self.cpu.x = x;
        self.cpu.y = y;
        self.cpu.sp = sp;
        self.cpu.pc = pc;
        self.cpu.p = p;
        self.cpu.total_cycles = cpu_cycles;
        self.total_cycles = total_cycles;
        self.ram.copy_from_slice(ram);
        self.open_bus = open_bus;
        self.buttons = [b0, b1];
        self.shift_regs = [shift[0], shift[1]];
        self.strobe = strobe;
        self.ppu = ppu;
        self.apu = apu;
        self.cart = cart;
        self.ppu.frame_complete = false;
        self.nmi_defer = false;
        Ok(())
    }
}
