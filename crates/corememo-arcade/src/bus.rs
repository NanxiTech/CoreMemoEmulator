//! CPS-1（恐龙快打 / qsound 板）68000 地址总线。
//!
//! 参照 MAME `cps1.cpp::qsound_main_map`：
//! * `000000-1FFFFF` 程序 ROM
//! * `800000-800007` P1/P2 输入（低有效）
//! * `800018-80001F` 系统输入 / DIP
//! * `800030-800037` 投币控制
//! * `800100-80013F` CPS-A 寄存器，图形基址 / 滚动 / 视频控制
//! * `800140-80017F` CPS-B 寄存器，层顺序 / 优先级
//! * `800180` 声音命令锁存
//! * `900000-92FFFF` 图形 RAM（VRAM）
//! * `F18000-F19FFF` / `F1E000-F1FFFF` QSound 共享 RAM
//! * `F1C000-F1C007` P3/P4 输入
//! * `FF0000-FFFFFF` 工作 RAM

use crate::rom::Cps1Roms;
use corememo_core::button;
use r68k::ram::{AddressBus, AddressSpace};
use std::sync::{Arc, Mutex};

pub const WRAM_SIZE: usize = 0x1_0000;
pub const GFXRAM_SIZE: usize = 0x3_0000;
/// MAME `qsound_ram%u` 是 0x1000 字节；68000 在 0x2000 字节窗口里按 word offset 访问。
pub const QRAM_SIZE: usize = 0x1000;

/// 68000 与 Z80 真正共享的 QSound RAM。
pub type SharedRam = Arc<Mutex<Vec<u8>>>;

/// CPS-A 寄存器字索引（MAME `CPS1_*` 常量 = 字节地址 / 2）。
pub const A_OBJ_BASE: usize = 0x00 / 2;
pub const A_SCROLL1_BASE: usize = 0x02 / 2;
pub const A_SCROLL2_BASE: usize = 0x04 / 2;
pub const A_SCROLL3_BASE: usize = 0x06 / 2;
pub const A_OTHER_BASE: usize = 0x08 / 2;
pub const A_PALETTE_BASE: usize = 0x0a / 2;
pub const A_SCROLL1_X: usize = 0x0c / 2;
pub const A_SCROLL1_Y: usize = 0x0e / 2;
pub const A_SCROLL2_X: usize = 0x10 / 2;
pub const A_SCROLL2_Y: usize = 0x12 / 2;
pub const A_SCROLL3_X: usize = 0x14 / 2;
pub const A_SCROLL3_Y: usize = 0x16 / 2;
pub const A_ROWSCROLL_OFFS: usize = 0x20 / 2;
pub const A_VIDEOCONTROL: usize = 0x22 / 2;

/// dino 的 CPS-B-21 QS2 配置（MAME `cps1_v.cpp` 配置表）。
pub const B_LAYER_CONTROL: usize = 0x0a / 2;
pub const B_PRIORITY: [usize; 4] = [0x0c / 2, 0x0e / 2, 0x00 / 2, 0x02 / 2];
pub const B_PALETTE_CONTROL: usize = 0x04 / 2;

/// 当前玩家按键（低有效电平，1 = 未按下）。
#[derive(Clone, Copy, Default)]
pub struct InputState {
    /// P1/P2 共用的 IN1 端口：低字节 P1、高字节 P2。
    pub p1: u16,
    pub p2: u16,
    /// P3 的 IN2 端口（0xf1c000）：方向 + 按键 1/2 + COIN3 + START3。
    pub p3: u16,
    /// P4 的 IN3 端口（0xf1c002）：方向 + 按键 1/2 + COIN4 + START4。
    pub p4: u16,
    /// IN0 系统口：COIN1/COIN2/SERVICE/START1/START2。
    pub system: u16,
}

impl InputState {
    /// 把 CoreMemoEmulator 统一按键位转换成 CPS-1 的低有效端口。
    ///
    /// 每玩家一个掩码（`buttons[0..4]` 对应 P1–P4）：
    /// * 方向、A/B/X、START 统一映射；
    /// * `COIN` 按玩家索引分别映射 COIN1–COIN4；
    /// * 兼容旧习惯：P1 的 L1/SELECT 也投币 1，R1 投币 2。
    pub fn from_buttons(buttons: &[u32; 4]) -> Self {
        // P1/P2 方向 + 按键 1/2/3。
        fn player(b: u32) -> u16 {
            let mut v = 0xffffu16;
            if b & button::RIGHT != 0 { v &= !0x0001; }
            if b & button::LEFT != 0 { v &= !0x0002; }
            if b & button::DOWN != 0 { v &= !0x0004; }
            if b & button::UP != 0 { v &= !0x0008; }
            if b & button::A != 0 { v &= !0x0010; }
            if b & button::B != 0 { v &= !0x0020; }
            if b & button::X != 0 { v &= !0x0040; }
            v
        }
        // IN2 / IN3（P3 / P4）：方向、按键 1/2、COIN3/4、START3/4。
        fn player34(b: u32) -> u16 {
            let mut v = 0xffffu16;
            if b & button::RIGHT != 0 { v &= !0x0001; }
            if b & button::LEFT != 0 { v &= !0x0002; }
            if b & button::DOWN != 0 { v &= !0x0004; }
            if b & button::UP != 0 { v &= !0x0008; }
            if b & button::A != 0 { v &= !0x0010; }
            if b & button::B != 0 { v &= !0x0020; }
            if b & button::COIN != 0 { v &= !0x0040; } // COIN3 / COIN4
            if b & button::START != 0 { v &= !0x0080; } // START3 / START4
            v
        }
        // IN0（系统口）：0x01/0x02 投币 1/2，0x04 服务，0x10/0x20 START 1/2。
        fn system(p1: u32, p2: u32) -> u16 {
            let mut v = 0xffffu16;
            if p1 & button::COIN != 0 || p1 & button::L1 != 0 || p1 & button::SELECT != 0 { v &= !0x0001; } // COIN1
            if p2 & button::COIN != 0 || p2 & button::R1 != 0 || p2 & button::SELECT != 0 { v &= !0x0002; } // COIN2
            if p1 & button::GUIDE != 0 { v &= !0x0004; } // SERVICE1
            if p1 & button::START != 0 { v &= !0x0010; } // START1
            if p2 & button::START != 0 || p1 & button::L2 != 0 { v &= !0x0020; } // START2
            v
        }
        Self {
            p1: player(buttons[0]),
            p2: player(buttons[1]),
            p3: player34(buttons[2]),
            p4: player34(buttons[3]),
            system: system(buttons[0], buttons[1]),
        }
    }
}

/// CPS-1 68000 总线。
pub struct Cps1Bus {
    pub program: Vec<u8>,
    pub gfxram: Vec<u8>,
    pub wram: Vec<u8>,
    pub qram0: SharedRam,
    pub qram1: SharedRam,
    /// CPS-A 寄存器（32 字）。
    pub cps_a: [u16; 32],
    /// CPS-B 寄存器（32 字）。
    pub cps_b: [u16; 32],
    pub input: InputState,
    pub sound_command: u16,
    pub coin_ctrl: u16,
    pub eeprom: u8,
    /// 是否在 VBlank（影响输入锁存，这里保留接口）。
    pub vblank: bool,
    /// 调试：统计各地址的字读取次数（键为地址）。
    pub read_counts: std::collections::HashMap<u32, u32>,
    pub trace_enabled: bool,
    /// 调试：最近 32 次写入的 (地址, 值)。
    pub recent_writes: std::collections::VecDeque<(u32, u8)>,
    /// 调试：最近读取的非 ROM 地址（Mutex 支持 &self 记录且保持 Send）。
    pub recent_reads: std::sync::Mutex<std::collections::VecDeque<u32>>,
    /// 调试：最近的 Q RAM 写入 (68000 地址, 值)。
    pub qram_write_log: std::sync::Mutex<std::collections::VecDeque<(u32, u8)>>,
    /// 调试：最近的 Q RAM 读取地址。
    pub qram_read_log: std::sync::Mutex<std::collections::VecDeque<u32>>,
}

impl Clone for Cps1Bus {
    fn clone(&self) -> Self {
        Self {
            program: self.program.clone(),
            gfxram: self.gfxram.clone(),
            wram: self.wram.clone(),
            qram0: Arc::new(Mutex::new(self.qram0.lock().unwrap().clone())),
            qram1: Arc::new(Mutex::new(self.qram1.lock().unwrap().clone())),
            cps_a: self.cps_a,
            cps_b: self.cps_b,
            input: self.input,
            sound_command: self.sound_command,
            coin_ctrl: self.coin_ctrl,
            eeprom: self.eeprom,
            vblank: self.vblank,
            read_counts: self.read_counts.clone(),
            trace_enabled: self.trace_enabled,
            recent_writes: self.recent_writes.clone(),
            recent_reads: std::sync::Mutex::new(
                self.recent_reads.lock().map(|q| q.clone()).unwrap_or_default()
            ),
            qram_write_log: std::sync::Mutex::new(std::collections::VecDeque::new()),
            qram_read_log: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }
}

impl Cps1Bus {
    pub fn new(roms: &Cps1Roms) -> Self {
        let mut cps_a = [0u16; 32];
        // MAME video_start 默认值。
        cps_a[A_OBJ_BASE] = 0x9200;
        cps_a[A_SCROLL1_BASE] = 0x9000;
        cps_a[A_SCROLL2_BASE] = 0x9040;
        cps_a[A_SCROLL3_BASE] = 0x9080;
        cps_a[A_OTHER_BASE] = 0x9100;
        Self {
            program: roms.program.clone(),
            gfxram: vec![0; GFXRAM_SIZE],
            wram: vec![0; WRAM_SIZE],
            qram0: Arc::new(Mutex::new(vec![0; QRAM_SIZE])),
            qram1: Arc::new(Mutex::new(vec![0; QRAM_SIZE])),
            cps_a,
            cps_b: [0; 32],
            input: InputState::default(),
            sound_command: 0,
            coin_ctrl: 0,
            eeprom: 0xff,
            vblank: false,
            read_counts: std::collections::HashMap::new(),
            trace_enabled: false,
            recent_writes: std::collections::VecDeque::with_capacity(64),
            recent_reads: std::sync::Mutex::new(std::collections::VecDeque::with_capacity(64)),
            qram_write_log: std::sync::Mutex::new(std::collections::VecDeque::new()),
            qram_read_log: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }

    fn log_qram_write(&self, addr: u32, value: u8) {
        if let Ok(mut q) = self.qram_write_log.lock() {
            if q.len() >= 256 {
                q.pop_front();
            }
            q.push_back((addr, value));
        }
    }

    fn log_qram_read(&self, addr: u32) {
        if let Ok(mut q) = self.qram_read_log.lock() {
            if q.len() >= 256 {
                q.pop_front();
            }
            q.push_back(addr);
        }
    }

    fn rd8(&self, addr: u32) -> u8 {
        let a = addr as usize;
        if self.trace_enabled && addr >= 0x800000 {
            if let Ok(mut q) = self.recent_reads.lock() {
                q.push_back(addr);
                if q.len() > 128 { q.pop_front(); }
            }
        }
        match addr {
            0x0000_0000..=0x001f_ffff => self.program.get(a).copied().unwrap_or(0),
            0x0080_0000..=0x0080_0007 => {
                // IN1 是 16 位端口：高字节（偶地址）= P2，低字节（奇地址）= P1。
                if a & 1 == 0 {
                    (self.input.p2 & 0xff) as u8
                } else {
                    (self.input.p1 & 0xff) as u8
                }
            }
            0x0080_0018..=0x0080_001f => {
                // MAME cps1_dsw_r: 高字节 = IN0（投币 / START / 服务），低字节恒 0xff；
                // DSWA/DSWB/DSWC 在 dino 中全部为 1（未使用 / Freeze Off）。
                if a == 0x0080_0018 {
                    (self.input.system & 0xff) as u8
                } else {
                    0xff
                }
            }
            0x0080_0140..=0x0080_017f => {
                // MAME `cps1_cps_b_r()`: for `dino` (CPS_B_21_QS2) every special
                // port is -1, so all CPS-B reads fall through to 0xffff. The
                // register array is write-only from the main CPU's perspective.
                0xff
            }
            0x0090_0000..=0x0092_ffff => self.gfxram[a - 0x0090_0000],
            0x00f1_8000..=0x00f1_9fff => {
                // MAME qsound_sharedram_r：高字节恒为 0xff，低字节为 RAM 数据。
                self.log_qram_read(addr);
                if a & 1 == 0 {
                    0xff
                } else {
                    self.qram0.lock().unwrap()[((a - 0x00f1_8000) / 2) as usize]
                }
            }
            0x00f1_c000..=0x00f1_c007 => {
                // MAME qsound_main_map：0xf1c000-0xf1c003 是 IN2（P3）/ IN3（P4），
                // 两个字节返回同一个 8 位端口值（cps1_in2_r/in3_r 的 (in << 8) | in 在字节访问下等价）。
                match a {
                    0x00f1_c000 | 0x00f1_c001 => self.input.p3 as u8,
                    0x00f1_c002 | 0x00f1_c003 => self.input.p4 as u8,
                    0x00f1_c006 | 0x00f1_c007 => self.eeprom,
                    _ => 0xff,
                }
            }
            0x00f1_e000..=0x00f1_ffff => {
                self.log_qram_read(addr);
                if a & 1 == 0 {
                    0xff
                } else {
                    self.qram1.lock().unwrap()[((a - 0x00f1_e000) / 2) as usize]
                }
            }
            0x00ff_0000..=0x00ff_ffff => self.wram[a - 0x00ff_0000],
            _ => 0,
        }
    }

    fn wr8(&mut self, addr: u32, value: u8) {
        let a = addr as usize;
        let v = value as u16;
        if self.trace_enabled {
            self.recent_writes.push_back((addr, value));
            if self.recent_writes.len() > 64 {
                self.recent_writes.pop_front();
            }
        }
        match addr {
            0x0080_0030..=0x0080_0037 => {
                let shift = (a - 0x0080_0030) * 8;
                self.coin_ctrl = (self.coin_ctrl & !(0xff << shift)) | (v << shift);
            }
            0x0080_0100..=0x0080_013f => {
                let idx = (a - 0x0080_0100) / 2;
                if idx < self.cps_a.len() {
                    let shift = if a & 1 == 0 { 8 } else { 0 };
                    self.cps_a[idx] = (self.cps_a[idx] & !(0xff << shift)) | (v << shift);
                }
            }
            0x0080_0140..=0x0080_017f => {
                let idx = (a - 0x0080_0140) / 2;
                if idx < self.cps_b.len() {
                    let shift = if a & 1 == 0 { 8 } else { 0 };
                    self.cps_b[idx] = (self.cps_b[idx] & !(0xff << shift)) | (v << shift);
                }
            }
            0x0080_0180..=0x0080_0187 => self.sound_command = (self.sound_command & 0xff) | (v << 8),
            0x0080_0188..=0x0080_018f => { /* 声音淡出，静音实现忽略 */ }
            0x0090_0000..=0x0092_ffff => self.gfxram[a - 0x0090_0000] = value,
            0x00f1_8000..=0x00f1_9fff => {
                self.log_qram_write(addr, value);
                self.qram0.lock().unwrap()[((a - 0x00f1_8000) / 2) as usize] = value;
            }
            0x00f1_c006..=0x00f1_c007 => self.eeprom = value,
            0x00f1_e000..=0x00f1_ffff => {
                self.log_qram_write(addr, value);
                self.qram1.lock().unwrap()[((a - 0x00f1_e000) / 2) as usize] = value;
            }
            0x00ff_0000..=0x00ff_ffff => self.wram[a - 0x00ff_0000] = value,
            _ => {}
        }
    }
}

impl AddressBus for Cps1Bus {
    fn copy_from(&mut self, other: &Self) {
        self.program.clone_from(&other.program);
        self.gfxram.clone_from(&other.gfxram);
        self.wram.clone_from(&other.wram);
        *self.qram0.lock().unwrap() = other.qram0.lock().unwrap().clone();
        *self.qram1.lock().unwrap() = other.qram1.lock().unwrap().clone();
        self.cps_a = other.cps_a;
        self.cps_b = other.cps_b;
        self.input = other.input;
        self.sound_command = other.sound_command;
        self.coin_ctrl = other.coin_ctrl;
        self.eeprom = other.eeprom;
        self.vblank = other.vblank;
    }

    fn read_byte(&self, _space: AddressSpace, address: u32) -> u32 {
        self.rd8(address & 0xff_ffff) as u32
    }

    fn read_word(&self, _space: AddressSpace, address: u32) -> u32 {
        let a = address & 0xff_ffff;
        // MAME qsound_sharedram_r：16 位读返回 `qram[offset] | 0xff00`（高字节全 1）。
        if (0x00f1_8000..=0x00f1_9fff).contains(&a) {
            self.log_qram_read(a);
            if self.trace_enabled {
                if let Ok(mut q) = self.recent_reads.lock() {
                    q.push_back(a);
                    if q.len() > 128 { q.pop_front(); }
                }
            }
            return 0xff00 | self.qram0.lock().unwrap()[((a - 0x00f1_8000) / 2) as usize] as u32;
        }
        if (0x00f1_e000..=0x00f1_ffff).contains(&a) {
            self.log_qram_read(a);
            if self.trace_enabled {
                if let Ok(mut q) = self.recent_reads.lock() {
                    q.push_back(a);
                    if q.len() > 128 { q.pop_front(); }
                }
            }
            return 0xff00 | self.qram1.lock().unwrap()[((a - 0x00f1_e000) / 2) as usize] as u32;
        }
        ((self.rd8(a) as u32) << 8) | self.rd8(a.wrapping_add(1)) as u32
    }

    fn read_long(&self, space: AddressSpace, address: u32) -> u32 {
        let a = address & 0xff_ffff;
        ((self.read_word(space, a) << 16) | self.read_word(space, a.wrapping_add(2))) & 0xffff_ffff
    }

    fn write_byte(&mut self, _space: AddressSpace, address: u32, value: u32) {
        self.wr8(address & 0xff_ffff, value as u8);
    }

    fn write_word(&mut self, _space: AddressSpace, address: u32, value: u32) {
        let a = address & 0xff_ffff;
        // MAME qsound_sharedram_w：只写数据低 8 位到 qram[offset]（忽略高字节）。
        if (0x00f1_8000..=0x00f1_9fff).contains(&a) {
            self.log_qram_write(a, value as u8);
            if self.trace_enabled {
                self.recent_writes.push_back((a, value as u8));
                if self.recent_writes.len() > 64 {
                    self.recent_writes.pop_front();
                }
            }
            self.qram0.lock().unwrap()[((a - 0x00f1_8000) / 2) as usize] = value as u8;
            return;
        }
        if (0x00f1_e000..=0x00f1_ffff).contains(&a) {
            self.log_qram_write(a, value as u8);
            if self.trace_enabled {
                self.recent_writes.push_back((a, value as u8));
                if self.recent_writes.len() > 64 {
                    self.recent_writes.pop_front();
                }
            }
            self.qram1.lock().unwrap()[((a - 0x00f1_e000) / 2) as usize] = value as u8;
            return;
        }
        self.wr8(a, (value >> 8) as u8);
        self.wr8(a.wrapping_add(1), value as u8);
    }

    fn write_long(&mut self, _space: AddressSpace, address: u32, value: u32) {
        let a = address & 0xff_ffff;
        self.wr8(a, (value >> 24) as u8);
        self.wr8(a.wrapping_add(1), (value >> 16) as u8);
        self.wr8(a.wrapping_add(2), (value >> 8) as u8);
        self.wr8(a.wrapping_add(3), value as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use corememo_core::button;

    #[test]
    fn coin_button_maps_to_coin1() {
        // IN0 低有效：COIN1 = bit0，按下时为 0；COIN2 = bit1 保持高。
        let st = InputState::from_buttons(&[button::COIN, 0, 0, 0]);
        assert_eq!(st.system & 0x0001, 0);
        assert_eq!(st.system & 0x0002, 0x0002);

        // 未按时全 1。
        let idle = InputState::from_buttons(&[0, 0, 0, 0]);
        assert_eq!(idle.system, 0xffff);

        // 旧习惯 L1 / SELECT 仍可投币 1（仅 P1）。
        assert_eq!(InputState::from_buttons(&[button::L1, 0, 0, 0]).system & 0x0001, 0);
        assert_eq!(InputState::from_buttons(&[button::SELECT, 0, 0, 0]).system & 0x0001, 0);
    }

    #[test]
    fn coin_button_maps_per_player_to_coin1_to_4() {
        // P1 → COIN1（IN0 bit0）；P2 → COIN2（IN0 bit1）；P3 → COIN3（IN2 bit6）；P4 → COIN4（IN3 bit6）。
        let s1 = InputState::from_buttons(&[button::COIN, 0, 0, 0]);
        assert_eq!(s1.system & 0x0002, 0x0002);
        let s2 = InputState::from_buttons(&[0, button::COIN, 0, 0]);
        assert_eq!(s2.system & 0x0001, 0x0001);
        assert_eq!(s2.system & 0x0002, 0);
        let s3 = InputState::from_buttons(&[0, 0, button::COIN, 0]);
        assert_eq!(s3.p3 & 0x0040, 0);
        assert_eq!(s3.p4 & 0x0040, 0x0040);
        let s4 = InputState::from_buttons(&[0, 0, 0, button::COIN]);
        assert_eq!(s4.p4 & 0x0040, 0);
        // P1 的 R1 不应再给 P2 投币。
        let p1r1 = InputState::from_buttons(&[button::R1, 0, 0, 0]);
        assert_eq!(p1r1.system & 0x0002, 0x0002);
    }

    #[test]
    fn p3_p4_ports_map_direction_buttons_coin_and_start() {
        let s = InputState::from_buttons(&[
            0,
            0,
            button::RIGHT | button::A | button::COIN | button::START,
            button::LEFT | button::B | button::COIN | button::START,
        ]);
        // P3：方向 + A + COIN3 + START3 都为低有效 0。
        assert_eq!(s.p3 & 0x0001, 0); // RIGHT
        assert_eq!(s.p3 & 0x0002, 0x0002); // LEFT 未按
        assert_eq!(s.p3 & 0x0010, 0); // A
        assert_eq!(s.p3 & 0x0040, 0); // COIN3
        assert_eq!(s.p3 & 0x0080, 0); // START3
        // P4：LEFT + B + COIN4 + START4。
        assert_eq!(s.p4 & 0x0001, 0x0001);
        assert_eq!(s.p4 & 0x0002, 0);
        assert_eq!(s.p4 & 0x0020, 0); // B
        assert_eq!(s.p4 & 0x0040, 0); // COIN4
        assert_eq!(s.p4 & 0x0080, 0); // START4
    }
}
