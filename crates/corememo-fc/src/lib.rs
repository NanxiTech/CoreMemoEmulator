//! FC（Famicom / NES）模拟器核心：`corememo-fc`。
//!
//! 组成：
//! * [`cpu`]：2A03 的 6502 内核
//! * [`ppu`]：2C02 图像处理器
//! * [`apu`]：2A03 音频处理器（含 DMC）
//! * [`cart`]：iNES 解析与 mapper 0/1/2/3/4/7
//! * [`nes`]：主机总线、手柄、DMA、帧循环与即时存档
//!
//! 通过 [`corememo_core::Core`] 对外提供统一接口，前端无需了解内部结构。

pub mod apu;
pub mod bus;
pub mod cart;
pub mod cpu;
pub mod nes;
pub mod palette;
pub mod ppu;

use corememo_core::{Core, CoreError, CoreFamily, CoreInfo};

pub use nes::Nes;

/// 核心描述（与 `corememo_core::CORES` 中 id=1 的条目保持一致）。
pub const CORE_INFO: CoreInfo = CoreInfo {
    family: CoreFamily::Fc,
    id: 1,
    name: "Famicom / NES",
    short_name: "FC",
    description: "6502 + 2C02 + APU, mappers 0/1/2/3/4/5/7/25/119/140",
    available: true,
    extensions: &["nes", "fds", "unf", "unif"],
};

/// FC 核心实现。
pub struct FcCore {
    nes: Option<Nes>,
}

impl Default for FcCore {
    fn default() -> Self {
        Self::new()
    }
}

impl FcCore {
    pub fn new() -> Self {
        Self { nes: None }
    }

    /// 直接访问内部 NES 状态（测试 / 调试器）。
    pub fn nes(&self) -> Option<&Nes> {
        self.nes.as_ref()
    }

    pub fn nes_mut(&mut self) -> Option<&mut Nes> {
        self.nes.as_mut()
    }
}

impl Core for FcCore {
    fn info(&self) -> CoreInfo {
        CORE_INFO
    }

    fn load_rom(&mut self, rom: &[u8]) -> Result<(), CoreError> {
        let cart = cart::Cart::from_ines(rom)?;
        self.nes = Some(Nes::new(cart));
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(n) = &mut self.nes {
            n.reset();
        }
    }

    fn run_frame(&mut self, buttons: &[u32; 4]) {
        if let Some(n) = &mut self.nes {
            n.run_frame(buttons);
        }
    }

    fn framebuffer(&self) -> &[u32] {
        self.nes.as_ref().map(|n| n.fb.as_slice()).unwrap_or(&[])
    }

    fn frame_width(&self) -> usize {
        ppu::WIDTH
    }

    fn frame_height(&self) -> usize {
        ppu::HEIGHT
    }

    fn audio_rate(&self) -> u32 {
        apu::SAMPLE_RATE
    }

    fn take_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(n) = &mut self.nes {
            n.apu.drain_audio(out);
        }
    }

    fn save_state(&mut self) -> Result<Vec<u8>, CoreError> {
        self.nes.as_ref().map(|n| n.save_state()).ok_or(CoreError::NoRom)
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.nes.as_mut().ok_or(CoreError::NoRom)?.load_state(data)
    }

    fn sram(&self) -> Option<&[u8]> {
        let n = self.nes.as_ref()?;
        if n.cart.has_battery() {
            Some(n.cart.prg_ram.as_slice())
        } else {
            None
        }
    }

    fn set_sram(&mut self, data: &[u8]) -> bool {
        let Some(n) = &mut self.nes else { return false };
        if !n.cart.has_battery() {
            return false;
        }
        let len = n.cart.prg_ram.len().min(data.len());
        n.cart.prg_ram[..len].copy_from_slice(&data[..len]);
        true
    }

    fn debug_read(&self, addr: u32) -> Option<u8> {
        self.nes.as_ref().map(|n| n.peek_cpu(addr as u16))
    }
}
