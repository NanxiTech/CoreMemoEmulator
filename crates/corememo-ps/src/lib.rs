//! PS（Sony PlayStation / PS1）模拟器核心：`corememo-ps`。
//!
//! 组成：
//! * [`cpu`]：MIPS R3000A 解释器（MIPS I、延迟槽、COP0 异常 / 中断）
//! * [`gte`]：几何变换协处理器（COP2）
//! * [`gpu`]：1MB VRAM、GP0 / GP1 命令与软件光栅化
//! * [`spu`]：24 声道 ADPCM / ADSR 音频
//! * [`cdrom`]：ISO / BIN 镜像解析与 CD-ROM 控制器
//! * [`bus`]：系统总线、内存映射、定时器、DMA、SIO 手柄与 HLE BIOS
//!
//! 通过 [`corememo_core::Core`] 对外提供统一接口，前端无需了解内部结构。

pub mod bus;
pub mod cdrom;
pub mod cpu;
pub mod gpu;
pub mod gte;
pub mod spu;

use bus::System;
use corememo_core::{Core, CoreError, CoreFamily, CoreInfo};

/// 核心描述（与 `corememo_core::CORES` 中 id=2 的条目保持一致）。
pub const CORE_INFO: CoreInfo = CoreInfo {
    family: CoreFamily::Ps,
    id: 2,
    name: "PlayStation",
    short_name: "PS",
    description: "R3000A + GTE + GPU + SPU",
    available: true,
    extensions: &["bin", "cue", "img", "iso", "chd", "exe"],
};

/// PS 核心实现。
pub struct PsCore {
    sys: Option<System>,
    framebuffer: Vec<u32>,
}

impl Default for PsCore {
    fn default() -> Self {
        Self::new()
    }
}

impl PsCore {
    pub fn new() -> Self {
        Self {
            sys: None,
            framebuffer: vec![0xFF00_0000; gpu::SCREEN_W * gpu::SCREEN_H],
        }
    }

    /// 直接访问内部整机状态（测试 / 调试器）。
    pub fn system(&self) -> Option<&System> {
        self.sys.as_ref()
    }

    pub fn system_mut(&mut self) -> Option<&mut System> {
        self.sys.as_mut()
    }

    /// HLE 控制台输出（putchar / puts / printf 等产生的文本）。
    pub fn console_output(&self) -> &[u8] {
        self.sys.as_ref().map(|s| s.bus.output.as_slice()).unwrap_or(&[])
    }
}

impl Core for PsCore {
    fn info(&self) -> CoreInfo {
        CORE_INFO
    }

    fn load_rom(&mut self, rom: &[u8]) -> Result<(), CoreError> {
        if rom.is_empty() {
            return Err(CoreError::InvalidRom("ROM 数据为空".into()));
        }
        let mut sys = System::new();
        let res = if rom.len() >= 8 && &rom[0..8] == b"PS-X EXE" {
            sys.load_exe(rom)
        } else {
            sys.load_disc(rom.to_vec())
        };
        res?;
        sys.bus.gpu.render(&mut self.framebuffer);
        self.sys = Some(sys);
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(sys) = &mut self.sys {
            sys.reset();
            sys.bus.gpu.render(&mut self.framebuffer);
        }
    }

    fn run_frame(&mut self, buttons: &[u32; 4]) {
        if let Some(sys) = &mut self.sys {
            sys.run_frame(buttons);
            sys.bus.gpu.render(&mut self.framebuffer);
        }
    }

    fn framebuffer(&self) -> &[u32] {
        &self.framebuffer
    }

    fn frame_width(&self) -> usize {
        gpu::SCREEN_W
    }

    fn frame_height(&self) -> usize {
        gpu::SCREEN_H
    }

    fn audio_rate(&self) -> u32 {
        spu::SAMPLE_RATE
    }

    fn take_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(sys) = &mut self.sys {
            sys.take_audio(out);
        }
    }

    fn save_state(&mut self) -> Result<Vec<u8>, CoreError> {
        self.sys.as_mut().ok_or(CoreError::NoRom)?.save_state()
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let sys = self.sys.as_mut().ok_or(CoreError::NoRom)?;
        sys.load_state(data)?;
        sys.bus.gpu.render(&mut self.framebuffer);
        Ok(())
    }

    fn debug_read(&self, addr: u32) -> Option<u8> {
        let sys = self.sys.as_ref()?;
        let p = addr & 0x1FFF_FFFF;
        if p < 0x0080_0000 {
            Some(sys.bus.ram[(p & 0x001F_FFFF) as usize])
        } else if (0x1F80_0000..=0x1F80_03FF).contains(&p) {
            Some(sys.bus.scratch[(p & 0x3FF) as usize])
        } else if (0x1FC0_0000..=0x1FC7_FFFF).contains(&p) {
            Some(sys.bus.bios[(p & 0x7FFFF) as usize])
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use corememo_core::button;

    fn make_exe(code: &[u32], entry: u32) -> Vec<u8> {
        let mut exe = vec![0u8; 0x800];
        exe[0..8].copy_from_slice(b"PS-X EXE");
        exe[0x10..0x14].copy_from_slice(&entry.to_le_bytes());
        exe[0x14..0x18].copy_from_slice(&0x8010_0000u32.to_le_bytes());
        exe[0x18..0x1C].copy_from_slice(&entry.to_le_bytes());
        exe[0x1C..0x20].copy_from_slice(&((code.len() * 4) as u32).to_le_bytes());
        exe[0x30..0x34].copy_from_slice(&0x801F_FF00u32.to_le_bytes());
        for c in code {
            exe.extend_from_slice(&c.to_le_bytes());
        }
        exe
    }

    /// 构造一个最小 ISO9660 镜像（PVD + 根目录 + SYSTEM.CNF + PSX.EXE）。
    fn make_iso(exe: &[u8]) -> Vec<u8> {
        const SEC: usize = 2048;
        let cnf = b"BOOT = cdrom:\\PSX.EXE;1\r\nTCB = 4\r\nEVENT = 10\r\nSTACK = 801FFFF0\r\n";
        let root_lba = 18u32;
        let cnf_lba = 19u32;
        let exe_lba = 20u32;
        let exe_sectors = (exe.len() + SEC - 1) / SEC;
        let total = 20 + exe_sectors;
        let mut iso = vec![0u8; total * SEC];

        // PVD
        let pvd = &mut iso[16 * SEC..17 * SEC];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        pvd[8..40].fill(b' ');
        pvd[40..72].fill(b' ');
        let name = b"COREMEMO_PS";
        pvd[40..40 + name.len()].copy_from_slice(name);
        pvd[80..84].copy_from_slice(&(total as u32).to_le_bytes());
        pvd[84..88].copy_from_slice(&(total as u32).to_be_bytes());
        pvd[128..130].copy_from_slice(&(SEC as u16).to_le_bytes());
        pvd[130..132].copy_from_slice(&(SEC as u16).to_be_bytes());
        // 根目录记录
        let rec = &mut pvd[156..190];
        rec[0] = 34;
        rec[2..6].copy_from_slice(&root_lba.to_le_bytes());
        rec[6..10].copy_from_slice(&root_lba.to_be_bytes());
        rec[10..14].copy_from_slice(&(SEC as u32).to_le_bytes());
        rec[14..18].copy_from_slice(&(SEC as u32).to_be_bytes());
        rec[25] = 0x02;
        rec[28..30].copy_from_slice(&1u16.to_le_bytes());
        rec[30..32].copy_from_slice(&1u16.to_be_bytes());
        rec[32] = 1;
        rec[33] = 0;
        pvd[881] = 1;

        // 卷描述符终止符
        let term = &mut iso[17 * SEC..18 * SEC];
        term[0] = 255;
        term[1..6].copy_from_slice(b"CD001");
        term[6] = 1;

        // 根目录
        let mut dir = Vec::new();
        let mut push_rec = |name: &[u8], lba: u32, size: u32, is_dir: bool| {
            let mut r = vec![0u8; 33 + name.len()];
            let len = if r.len() % 2 == 0 { r.len() } else { r.len() + 1 };
            r[0] = len as u8;
            r[2..6].copy_from_slice(&lba.to_le_bytes());
            r[6..10].copy_from_slice(&lba.to_be_bytes());
            r[10..14].copy_from_slice(&size.to_le_bytes());
            r[14..18].copy_from_slice(&size.to_be_bytes());
            r[25] = if is_dir { 0x02 } else { 0 };
            r[28..30].copy_from_slice(&1u16.to_le_bytes());
            r[30..32].copy_from_slice(&1u16.to_be_bytes());
            r[32] = name.len() as u8;
            r[33..33 + name.len()].copy_from_slice(name);
            r.resize(len, 0);
            dir.extend_from_slice(&r);
        };
        push_rec(&[0u8], root_lba, SEC as u32, true);
        push_rec(&[1u8], root_lba, SEC as u32, true);
        push_rec(b"SYSTEM.CNF;1", cnf_lba, cnf.len() as u32, false);
        push_rec(b"PSX.EXE;1", exe_lba, exe.len() as u32, false);
        iso[root_lba as usize * SEC..root_lba as usize * SEC + dir.len()].copy_from_slice(&dir);

        // SYSTEM.CNF
        let off = cnf_lba as usize * SEC;
        iso[off..off + cnf.len()].copy_from_slice(cnf);

        // PSX.EXE
        let off = exe_lba as usize * SEC;
        iso[off..off + exe.len()].copy_from_slice(exe);
        iso
    }

    #[test]
    fn exe_prints_and_draws_rect() {
        // 程序：
        //   addiu a0, zero, 'O'      ; putchar('O')
        //   addiu t1, zero, 0x3C
        //   jal   0x800000A0
        //   nop
        //   lui   t0, 0x1F80
        //   li    t1, 0x020000FF     ; GP0 填充
        //   sw    t1, 0x1810(t0)
        //   sw    zero, 0x1810(t0)   ; xy = 0,0
        //   li    t1, 0x00100010     ; wh = 16x16
        //   sw    t1, 0x1810(t0)
        //   li    t1, 0x03000000     ; GP1 显示使能
        //   sw    t1, 0x1814(t0)
        //   b     -1
        //   nop
        let code = [
            0x2404_004F, // addiu a0, zero, 'O'
            0x2409_003C, // addiu t1, zero, 0x3C
            0x0C00_0028, // jal 0x800000A0
            0x0000_0000, // nop
            0x3C08_1F80, // lui t0, 0x1F80
            0x3C09_0200, // lui t1, 0x0200
            0x3529_00FF, // ori t1, t1, 0x00FF
            0xAD09_1810, // sw t1, 0x1810(t0)
            0xAD00_1810, // sw zero, 0x1810(t0)
            0x3C09_0010, // lui t1, 0x0010
            0x3529_0010, // ori t1, t1, 0x0010
            0xAD09_1810, // sw t1, 0x1810(t0)
            0x3C09_0300, // lui t1, 0x0300
            0xAD09_1814, // sw t1, 0x1814(t0)
            0x1000_FFFF, // b -1
            0x0000_0000, // nop
        ];
        let exe = make_exe(&code, 0x8001_0000);
        let mut core = PsCore::new();
        core.load_rom(&exe).unwrap();
        core.run_frame(&[0; 4]);
        assert_eq!(core.console_output(), b"O");
        let fb = core.framebuffer();
        assert_eq!(fb.len(), 320 * 240);
        // 填充色 0x001F → 红色通道 0xFF
        assert_eq!(fb[0] & 0xFF, 0xFF);
        assert_eq!(fb[0] & 0xFF00, 0);
        assert_eq!(fb[20 * 320 + 20], 0xFF00_0000, "矩形外应为黑色");
    }

    #[test]
    fn iso_boots_system_cnf_exe() {
        let code = [
            0x2404_0049, // addiu a0, zero, 'I'
            0x2409_003C, // addiu t1, zero, 0x3C
            0x0C00_0028, // jal 0x800000A0
            0x0000_0000, // nop
            0x1000_FFFF, // b -1
            0x0000_0000,
        ];
        let exe = make_exe(&code, 0x8001_0000);
        let iso = make_iso(&exe);
        let mut core = PsCore::new();
        core.load_rom(&iso).unwrap();
        for _ in 0..8 {
            core.run_frame(&[0; 4]);
        }
        assert_eq!(core.console_output(), b"I");
        assert!(core.system().unwrap().bus.cdrom.disc.is_some());
    }

    #[test]
    fn save_state_restores_framebuffer_and_cpu() {
        let code = [
            0x2404_0041, // 'A'
            0x2409_003C,
            0x0C00_0028,
            0x0000_0000,
            0x3C08_1F80,
            0x3C09_0200,
            0x3529_00FF,
            0xAD09_1810,
            0xAD00_1810,
            0x3C09_0010,
            0x3529_0010,
            0xAD09_1810,
            0x3C09_0300,
            0xAD09_1814,
            0x1000_FFFF,
            0x0000_0000,
        ];
        let exe = make_exe(&code, 0x8001_0000);
        let mut core = PsCore::new();
        core.load_rom(&exe).unwrap();
        core.run_frame(&[0; 4]);
        let state = core.save_state().unwrap();
        let fb_before = core.framebuffer().to_vec();
        core.run_frame(&[0; 4]);
        core.load_state(&state).unwrap();
        assert_eq!(core.framebuffer(), &fb_before[..]);
    }

    #[test]
    fn invalid_rom_is_rejected() {
        let mut core = PsCore::new();
        assert!(core.load_rom(b"not a ps rom").is_err());
        assert!(core.save_state().is_err());
    }

    #[test]
    fn input_bits_reach_controller() {
        let code = [
            0x3C08_1F80,
            0x2409_0001, // 0x01
            0xAD09_1040,
            0x2409_0042, // 0x42
            0xAD09_1040,
            0x1000_FFFF,
            0x0000_0000,
        ];
        let exe = make_exe(&code, 0x8001_0000);
        let mut core = PsCore::new();
        core.load_rom(&exe).unwrap();
        core.run_frame(&[button::A | button::START, 0, 0, 0]);
        let sys = core.system().unwrap();
        assert_eq!(sys.bus.buttons[0], button::A | button::START);
    }
}
