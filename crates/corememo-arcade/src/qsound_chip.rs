//! QSound 芯片 HLE 模型（16 声道立体声采样播放器）。
//!
//! 参照 MAME 0.170 `src/devices/sound/qsound.cpp`（Paul Leaman / Miguel Angel Horna
//! 的 HLE 实现）。新版 MAME 已改为 DSP16A LLE，需要额外的 `dl-1425.bin` 微码 ROM，
//! 而恐龙快打（`dinoxa`）的 ROM 集里没有该文件，因此沿用 HLE 行为：
//!
//! * Z80 向 `D000` / `D001` 写数据字的高 / 低字节，向 `D002` 写命令地址（触发写入）。
//! * 命令地址 `0x00-0x7F`：`ch = addr >> 3`、`reg = addr & 7`。
//!   - reg0：bank（`data << 16`，注意 MAME 里声道号会 `(ch + 1) & 0xf`）
//!   - reg1：起始/当前地址；reg2：频率（0 = key off）；reg3：key on（清零步进）
//!   - reg4：循环地址（相对末尾的回退量）；reg5：结束地址；reg6：音量
//! * 命令地址 `0x80-0x8F`：声像（pan），`(data & 0x3f) - 0x10` 钳到 `0..=0x20`。
//! * 命令地址 `0xBA-0xC9`：reg9（未使用）。
//! * 芯片输出采样率 4MHz / 166 ≈ 24096 Hz，每声道 8-bit 有符号 PCM 样本。

/// QSound 声道数。
pub const CHANNEL_COUNT: usize = 16;
/// 芯片输出采样率：MAME `clock() / 166`（QSound 时钟 4MHz）。
pub const CHIP_SAMPLE_RATE: u32 = 4_000_000 / 166;
/// 采样 ROM 大小（4 × 512KB = 2MB）掩码。
const SAMPLE_ROM_MASK: usize = 0x20_0000 - 1;

/// 单个声道寄存器与运行状态。
#[derive(Clone, Copy, Default)]
struct Channel {
    /// 采样 bank（`data << 16`）。
    bank: u32,
    /// 当前采样地址。
    address: u32,
    /// 循环回退量（相对末尾）。
    loop_addr: u16,
    /// 结束地址。
    end: u16,
    /// 播放频率（步进增量）。
    freq: u32,
    /// 主音量。
    vol: u16,
    /// 是否启用（key on / key off）。
    enabled: bool,
    /// 左 / 右声道声像音量（由 pan table 计算）。
    lvol: i32,
    rvol: i32,
    /// 小数步进累积。
    step_ptr: u32,
}

/// QSound 芯片（HLE）。
pub struct QsoundChip {
    channels: [Channel; CHANNEL_COUNT],
    pan_table: [i32; 33],
    /// 命令数据锁存（D000 高字节 / D001 低字节）。
    latch: u16,
    /// 采样 ROM（4 × 512KB 拼接）。
    sample_rom: Vec<u8>,
}

impl QsoundChip {
    /// 用采样 ROM 构造芯片，并按 MAME `device_start()` 初始化声道与声像。
    pub fn new(samples: &[u8]) -> Self {
        let mut pan_table = [0i32; 33];
        for (i, p) in pan_table.iter_mut().enumerate() {
            *p = ((256.0 / 32.0f64.sqrt()) * (i as f64).sqrt()) as i32;
        }
        let mut chip = Self {
            channels: [Channel::default(); CHANNEL_COUNT],
            pan_table,
            latch: 0,
            sample_rom: samples.to_vec(),
        };
        // MAME device_start(): 逆序清零 0x00-0x7F，再把 0x80-0x8F 声像设为 0x120（居中）。
        for addr in (0..=0x7fu8).rev() {
            chip.write_data(addr, 0);
        }
        for addr in 0x80..0x90u8 {
            chip.write_data(addr, 0x120);
        }
        chip
    }

    /// Z80 写 QSound 寄存器（`D000`/`D001`/`D002` 对应 offset 0/1/2）。
    pub fn write_reg(&mut self, offset: usize, value: u8) {
        match offset {
            0 => self.latch = (self.latch & 0x00ff) | ((value as u16) << 8),
            1 => self.latch = (self.latch & 0xff00) | value as u16,
            2 => {
                let data = self.latch;
                self.write_data(value, data);
            }
            _ => {}
        }
    }

    /// 当前锁存的命令数据字（调试用）。
    pub fn latch(&self) -> u16 {
        self.latch
    }

    /// 某声道是否启用（调试 / 测试用）。
    pub fn channel_enabled(&self, ch: usize) -> bool {
        self.channels.get(ch).map(|c| c.enabled).unwrap_or(false)
    }

    fn write_data(&mut self, address: u8, data: u16) {
        let (mut ch, reg) = if address < 0x80 {
            ((address >> 3) as usize, address & 7)
        } else if address < 0x90 {
            ((address & 0x0f) as usize, 8)
        } else if (0xba..0xca).contains(&address) {
            ((address - 0xba) as usize, 9)
        } else {
            // 未知寄存器，MAME 忽略。
            return;
        };

        match reg {
            0 => {
                // MAME: ch = (ch + 1) & 0xf; bank = data << 16
                ch = (ch + 1) & 0x0f;
                self.channels[ch].bank = (data as u32) << 16;
            }
            1 => self.channels[ch].address = data as u32,
            2 => {
                self.channels[ch].freq = data as u32;
                if data == 0 {
                    // key off
                    self.channels[ch].enabled = false;
                }
            }
            3 => {
                // key on（值无关，通常写 0x8000）
                self.channels[ch].enabled = true;
                self.channels[ch].step_ptr = 0;
            }
            4 => self.channels[ch].loop_addr = data,
            5 => self.channels[ch].end = data,
            6 => self.channels[ch].vol = data,
            8 => {
                let mut pan = (data & 0x3f) as i32 - 0x10;
                pan = pan.clamp(0, 0x20);
                self.channels[ch].rvol = self.pan_table[pan as usize];
                self.channels[ch].lvol = self.pan_table[(0x20 - pan) as usize];
            }
            9 => {
                // 未知寄存器（MAME 忽略）
            }
            _ => {}
        }
    }

    /// 生成一个芯片采样（左、右声道混合值）。
    ///
    /// 语义与 MAME `sound_stream_update` 一致：先按 `step_ptr >> 12` 推进地址，
    /// 再累加小数步进；到达末尾时按 loop 回退或停止。
    pub fn next_sample(&mut self) -> (i32, i32) {
        let mut l = 0i32;
        let mut r = 0i32;
        for ch in self.channels.iter_mut() {
            if !ch.enabled {
                continue;
            }
            ch.address = ch.address.wrapping_add(ch.step_ptr >> 12);
            ch.step_ptr &= 0xfff;
            ch.step_ptr = ch.step_ptr.wrapping_add(ch.freq);

            if ch.address >= ch.end as u32 {
                if ch.loop_addr != 0 {
                    ch.address = ch.address.wrapping_sub(ch.loop_addr as u32);
                    if ch.address >= ch.end as u32 {
                        ch.address = (ch.end as u32).wrapping_sub(ch.loop_addr as u32);
                    }
                    ch.address &= 0xffff;
                } else {
                    ch.enabled = false;
                    continue;
                }
            }

            let idx = ((ch.bank | ch.address) as usize) & SAMPLE_ROM_MASK;
            let sample = self.sample_rom.get(idx).copied().unwrap_or(0) as i8 as i32;
            l += (sample * ch.lvol * ch.vol as i32) >> 14;
            r += (sample * ch.rvol * ch.vol as i32) >> 14;
        }
        (l, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一段测试采样 ROM：每个地址放不同幅度的有符号样本。
    fn test_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x20_0000];
        for (i, b) in rom.iter_mut().take(0x1000).enumerate() {
            *b = (i as i8) as u8; // 0,1,2,...,127,-128,-127,...
        }
        rom
    }

    /// 写一个完整命令：高字节到 D000、低字节到 D001、地址到 D002。
    fn cmd(chip: &mut QsoundChip, addr: u8, data: u16) {
        chip.write_reg(0, (data >> 8) as u8);
        chip.write_reg(1, data as u8);
        chip.write_reg(2, addr);
    }

    #[test]
    fn pan_table_is_symmetric() {
        let chip = QsoundChip::new(&[]);
        assert_eq!(chip.pan_table[0], 0);
        assert_eq!(chip.pan_table[32], 256);
        assert_eq!(chip.pan_table[16], 181);
        assert_eq!(chip.pan_table[8], 128);
    }

    #[test]
    fn key_on_produces_audio_and_key_off_stops() {
        let mut chip = QsoundChip::new(&test_rom());
        let ch = 0u8;
        // bank=0（reg0 写 ch-1 的地址，MAME 里声道号 +1）
        cmd(&mut chip, ((ch.wrapping_sub(1) & 0xf) << 3) | 0, 0);
        cmd(&mut chip, (ch << 3) | 1, 0); // 起始地址
        cmd(&mut chip, (ch << 3) | 5, 0x1000); // 结束地址
        cmd(&mut chip, (ch << 3) | 4, 0); // 不循环
        cmd(&mut chip, (ch << 3) | 6, 0x4000); // 音量
        cmd(&mut chip, 0x80 | ch, 0x120); // 居中
        cmd(&mut chip, (ch << 3) | 2, 0x1000); // 频率
        cmd(&mut chip, (ch << 3) | 3, 0x8000); // key on
        assert!(chip.channel_enabled(0));

        let mut nonzero = 0;
        for _ in 0..2000 {
            let (l, r) = chip.next_sample();
            if l != 0 || r != 0 {
                nonzero += 1;
            }
            assert_eq!(l, r, "居中的声道左右应一致");
        }
        assert!(nonzero > 100, "key on 后应产生非零音频");

        // key off：频率写 0
        cmd(&mut chip, (ch << 3) | 2, 0);
        assert!(!chip.channel_enabled(0));
    }

    #[test]
    fn pan_controls_left_and_right_volume() {
        let mut chip = QsoundChip::new(&test_rom());
        let ch = 1u8;
        cmd(&mut chip, ((ch.wrapping_sub(1) & 0xf) << 3) | 0, 0);
        cmd(&mut chip, (ch << 3) | 1, 0);
        cmd(&mut chip, (ch << 3) | 5, 0x1000);
        cmd(&mut chip, (ch << 3) | 6, 0x4000);
        cmd(&mut chip, 0x80 | ch, 0x130); // 最右：pan = 0x20
        cmd(&mut chip, (ch << 3) | 2, 0x1000);
        cmd(&mut chip, (ch << 3) | 3, 0x8000);

        let mut max_l = 0i32;
        let mut max_r = 0i32;
        for _ in 0..500 {
            let (l, r) = chip.next_sample();
            max_l = max_l.max(l.abs());
            max_r = max_r.max(r.abs());
        }
        assert_eq!(max_l, 0, "最右声像左声道应为 0");
        assert!(max_r > 0, "最右声像右声道应非零");
    }

    #[test]
    fn loop_wraps_to_loop_start() {
        let mut chip = QsoundChip::new(&test_rom());
        let ch = 2u8;
        cmd(&mut chip, ((ch.wrapping_sub(1) & 0xf) << 3) | 0, 0);
        cmd(&mut chip, (ch << 3) | 1, 0x100);
        cmd(&mut chip, (ch << 3) | 5, 0x140); // end
        cmd(&mut chip, (ch << 3) | 4, 0x40); // loop = end - loop = 0x100
        cmd(&mut chip, (ch << 3) | 6, 0x4000);
        cmd(&mut chip, (ch << 3) | 2, 0x4000); // 每样本步进 4
        cmd(&mut chip, (ch << 3) | 3, 0x8000);

        for _ in 0..10000 {
            chip.next_sample();
        }
        assert!(chip.channel_enabled(2), "循环样本不应停止");
        assert_eq!(chip.channels[2].address >= 0x100 && chip.channels[2].address < 0x140, true);
    }

    #[test]
    fn unlooped_sample_stops_at_end() {
        let mut chip = QsoundChip::new(&test_rom());
        let ch = 3u8;
        cmd(&mut chip, ((ch.wrapping_sub(1) & 0xf) << 3) | 0, 0);
        cmd(&mut chip, (ch << 3) | 1, 0x10);
        cmd(&mut chip, (ch << 3) | 5, 0x20); // end
        cmd(&mut chip, (ch << 3) | 4, 0); // 不循环
        cmd(&mut chip, (ch << 3) | 6, 0x4000);
        cmd(&mut chip, (ch << 3) | 2, 0x1000);
        cmd(&mut chip, (ch << 3) | 3, 0x8000);

        for _ in 0..100 {
            chip.next_sample();
        }
        assert!(!chip.channel_enabled(3), "非循环样本到末尾应自动停止");
    }
}
