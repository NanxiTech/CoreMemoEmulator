//! 光盘镜像（ISO / 原始 BIN 扇区）解析与 PS1 CD-ROM 控制器。
//!
//! 镜像层：识别 2048 字节用户数据扇区（.iso / .img）与 2352 字节原始扇区（.bin），
//! 提供 ISO9660 目录查找（HLE 启动与 BIOS 文件 API 使用）。
//! 控制器层：实现游戏常用的 Getstat / Setloc / ReadN / ReadS / Pause / Init / Setmode /
//! Getparam / GetID / Test 等命令，以及中断队列、响应 / 数据 FIFO 与 DMA 读取。

use std::collections::VecDeque;

const SECTOR_USER: usize = 2048;
const SECTOR_RAW: usize = 2352;

/// 光盘镜像。
pub struct Disc {
    data: Vec<u8>,
    /// 每个扇区的字节数（2048 或 2352）
    sector_size: usize,
    /// 用户数据在扇区内的偏移（ISO 为 0；Mode1 为 16；Mode2 Form1 为 24）
    data_offset: usize,
    pub sector_count: u32,
}

impl Disc {
    /// 解析镜像：支持 ISO（2048）与 BIN（2352，Mode1/Mode2）。
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < SECTOR_USER * 20 {
            return Err("光盘镜像过小".into());
        }
        let is_iso = data.len() >= 0x8000 + 8 && &data[0x8000..0x8006] == b"\x01CD001";
        if is_iso && data.len() % SECTOR_USER == 0 {
            let count = (data.len() / SECTOR_USER) as u32;
            return Ok(Self { data, sector_size: SECTOR_USER, data_offset: 0, sector_count: count });
        }
        if data.len() % SECTOR_RAW == 0 {
            let s16 = 16 * SECTOR_RAW;
            let mode1 = data.len() > s16 + 16 + 8 && &data[s16 + 16..s16 + 22] == b"\x01CD001";
            let mode2 = data.len() > s16 + 24 + 8 && &data[s16 + 24..s16 + 30] == b"\x01CD001";
            if mode1 || mode2 {
                let count = (data.len() / SECTOR_RAW) as u32;
                let data_offset = if mode1 { 16 } else { 24 };
                return Ok(Self { data, sector_size: SECTOR_RAW, data_offset, sector_count: count });
            }
        }
        Err("无法识别的光盘镜像格式（支持 .iso / .img / .bin）".into())
    }

    /// 读取 LBA 扇区的 2048 字节用户数据。
    pub fn read_user_sector(&self, lba: u32, out: &mut [u8; SECTOR_USER]) -> bool {
        if lba >= self.sector_count {
            return false;
        }
        let base = lba as usize * self.sector_size + self.data_offset;
        if base + SECTOR_USER > self.data.len() {
            return false;
        }
        out.copy_from_slice(&self.data[base..base + SECTOR_USER]);
        true
    }

    /// 读取原始扇区（2352 字节；ISO 镜像时拼接 12 字节同步头 + 2048 数据 + 尾部补 0）。
    pub fn read_raw_sector(&self, lba: u32, out: &mut [u8; SECTOR_RAW]) -> bool {
        if lba >= self.sector_count {
            return false;
        }
        if self.sector_size == SECTOR_RAW {
            let base = lba as usize * SECTOR_RAW;
            out.copy_from_slice(&self.data[base..base + SECTOR_RAW]);
            return true;
        }
        out.fill(0);
        out[0] = 0x00;
        for b in out[1..11].iter_mut() {
            *b = 0xFF;
        }
        out[11] = 0x00;
        let mut user = [0u8; SECTOR_USER];
        if !self.read_user_sector(lba, &mut user) {
            return false;
        }
        out[16..16 + SECTOR_USER].copy_from_slice(&user);
        true
    }

    /// 读取文件内容（按 ISO9660 路径查找）。
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let (lba, size) = self.lookup(path)?;
        let mut out = vec![0u8; size as usize];
        let mut sector = [0u8; SECTOR_USER];
        let mut remaining = size as usize;
        let mut pos = 0usize;
        let mut cur = lba;
        while remaining > 0 {
            if !self.read_user_sector(cur, &mut sector) {
                break;
            }
            let n = remaining.min(SECTOR_USER);
            out[pos..pos + n].copy_from_slice(&sector[..n]);
            pos += n;
            remaining -= n;
            cur += 1;
        }
        Some(out)
    }

    /// ISO9660 路径查找，返回 (起始 LBA, 字节大小)。
    pub fn lookup(&self, path: &str) -> Option<(u32, u32)> {
        let mut parts: Vec<String> = path
            .replace('\\', "/")
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(|s| s.to_ascii_uppercase())
            .collect();
        if parts.is_empty() {
            return None;
        }
        let mut dir_lba = self.root_dir_lba()?;
        let mut dir_size = self.root_dir_size()?;
        while parts.len() > 1 {
            let name = parts.remove(0);
            let (lba, size, is_dir) = self.find_entry(dir_lba, dir_size, &name)?;
            if !is_dir {
                return None;
            }
            dir_lba = lba;
            dir_size = size;
        }
        let last = parts.remove(0);
        let (lba, size, is_dir) = self.find_entry(dir_lba, dir_size, &last)?;
        if is_dir {
            return None;
        }
        Some((lba, size))
    }

    fn pvd_sector(&self) -> [u8; SECTOR_USER] {
        let mut sector = [0u8; SECTOR_USER];
        let _ = self.read_user_sector(16, &mut sector);
        sector
    }

    pub fn root_dir_lba(&self) -> Option<u32> {
        let s = self.pvd_sector();
        Some(u32::from_le_bytes([s[158], s[159], s[160], s[161]]))
    }

    pub fn root_dir_size(&self) -> Option<u32> {
        let s = self.pvd_sector();
        Some(u32::from_le_bytes([s[166], s[167], s[168], s[169]]))
    }

    /// 在目录中查找条目（名称不区分大小写，忽略 ";1" 版本后缀）。
    fn find_entry(&self, dir_lba: u32, dir_size: u32, name: &str) -> Option<(u32, u32, bool)> {
        let want = name.trim_end_matches(";1");
        let sectors = (dir_size as usize + SECTOR_USER - 1) / SECTOR_USER;
        let mut sector = [0u8; SECTOR_USER];
        for s in 0..sectors {
            if !self.read_user_sector(dir_lba + s as u32, &mut sector) {
                break;
            }
            let mut pos = 0usize;
            while pos < SECTOR_USER {
                let len = sector[pos] as usize;
                if len == 0 {
                    break;
                }
                if pos + len > SECTOR_USER {
                    break;
                }
                let rec = &sector[pos..pos + len];
                let lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
                let size = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
                let flags = rec[25];
                let name_len = rec[32] as usize;
                if 33 + name_len <= rec.len() {
                    let raw_name = &rec[33..33 + name_len];
                    let entry_name = String::from_utf8_lossy(raw_name).to_string();
                    let entry_name = entry_name.trim_end_matches('\0').to_string();
                    let entry_name = entry_name.trim_end_matches(";1");
                    if entry_name.eq_ignore_ascii_case(want) {
                        return Some((lba, size, flags & 0x02 != 0));
                    }
                }
                pos += len;
            }
        }
        None
    }
}

/// 控制器中断事件（按顺序交付）。
struct IrqEvent {
    kind: u8,
    response: Vec<u8>,
}

pub struct CdRom {
    pub disc: Option<Disc>,
    pub index: u8,
    param_fifo: Vec<u8>,
    response_fifo: VecDeque<u8>,
    irq_queue: VecDeque<IrqEvent>,
    /// HINTSTS 低 3 位：当前中断类型（0 无）
    current_irq: u8,
    irq_enable: u8,
    status: u8,
    mode: u8,
    /// 当前读取位置（LBA）
    pub sector: u32,
    pub setloc_lba: u32,
    reading: bool,
    muted: bool,
    /// 数据 FIFO（当前扇区）
    data: Vec<u8>,
    data_pos: usize,
    raw_data: bool,
    /// 最近一次 GetlocL 用的子通道信息
    subchannel: [u8; 8],
    /// 是否已产生光驱 IRQ（电平）
    irq_line: bool,
}

impl Default for CdRom {
    fn default() -> Self {
        Self::new()
    }
}

impl CdRom {
    pub fn new() -> Self {
        Self {
            disc: None,
            index: 0,
            param_fifo: Vec::new(),
            response_fifo: VecDeque::new(),
            irq_queue: VecDeque::new(),
            current_irq: 0,
            irq_enable: 0x1F,
            status: 0x02,
            mode: 0x20,
            sector: 0,
            setloc_lba: 0,
            reading: false,
            muted: false,
            data: Vec::new(),
            data_pos: 0,
            raw_data: false,
            subchannel: [0; 8],
            irq_line: false,
        }
    }

    pub fn reset(&mut self) {
        let disc = self.disc.take();
        *self = Self::new();
        self.disc = disc;
    }

    pub fn set_disc(&mut self, disc: Disc) {
        self.disc = Some(disc);
        self.reset();
    }

    pub fn irq_line(&self) -> bool {
        self.irq_line
    }

    fn update_irq_line(&mut self) {
        self.irq_line = (self.current_irq & 7) != 0 && (self.irq_enable & 0x1F & (1 << (self.current_irq - 1))) != 0;
        if (self.irq_enable & 0x1F) == 0x1F {
            self.irq_line = (self.current_irq & 7) != 0;
        }
    }

    fn status_byte(&self) -> u8 {
        let mut s = 0x02u8; // motor on
        if self.reading {
            s |= 0x20;
        }
        s
    }

    fn push_irq(&mut self, kind: u8, response: &[u8]) {
        self.irq_queue.push_back(IrqEvent { kind, response: response.to_vec() });
        if self.current_irq == 0 {
            self.deliver_next();
        }
    }

    fn deliver_next(&mut self) {
        if let Some(ev) = self.irq_queue.pop_front() {
            self.current_irq = ev.kind & 7;
            self.response_fifo.clear();
            for b in ev.response {
                self.response_fifo.push_back(b);
            }
            // 响应 FIFO 不足 16 字节时以 0 填充（硬件行为，游戏通常按需读取）
            while self.response_fifo.len() < 16 {
                self.response_fifo.push_back(0);
            }
        } else {
            self.current_irq = 0;
        }
        self.update_irq_line();
    }

    fn ack_irq(&mut self) {
        if self.current_irq != 0 {
            self.current_irq = 0;
            self.deliver_next();
        }
    }

    // ------------------------------------------------------------------
    // 寄存器接口（offset 0..3）
    // ------------------------------------------------------------------

    pub fn read8(&mut self, offset: u32) -> u8 {
        match (self.index & 3, offset & 3) {
            (_, 0) => {
                let mut s = self.index & 3;
                if self.param_fifo.is_empty() {
                    s |= 0x08;
                }
                if self.param_fifo.len() < 16 {
                    s |= 0x10;
                }
                if !self.response_fifo.is_empty() {
                    s |= 0x20;
                }
                if self.data_pos < self.data.len() {
                    s |= 0x40;
                }
                s
            }
            (_, 1) => self.response_fifo.pop_front().unwrap_or(0),
            (_, 2) => self.read_data8(),
            (1 | 3, 3) => {
                // HINTSTS：低 3 位中断类型 + bit5..7 恒 1
                0xE0 | (self.current_irq & 7)
            }
            (_, 3) => 0xE0 | (self.irq_enable & 0x1F),
            _ => 0,
        }
    }

    pub fn read16_data(&mut self) -> u16 {
        let hi = self.read_data8() as u16;
        let lo = self.read_data8() as u16;
        (hi << 8) | lo
    }

    pub fn read32_data(&mut self) -> u32 {
        let w0 = self.read16_data() as u32;
        let w1 = self.read16_data() as u32;
        w0 | (w1 << 16)
    }

    fn read_data8(&mut self) -> u8 {
        if self.data_pos < self.data.len() {
            let b = self.data[self.data_pos];
            self.data_pos += 1;
            if self.data_pos >= self.data.len() {
                self.on_data_drained();
            }
            b
        } else {
            0
        }
    }

    fn on_data_drained(&mut self) {
        if self.reading && self.disc.is_some() {
            self.sector = self.sector.wrapping_add(1);
            self.prepare_sector();
            self.push_irq(1, &[self.status_byte()]);
        }
    }

    pub fn write8(&mut self, offset: u32, val: u8) {
        match (self.index & 3, offset & 3) {
            (_, 0) => self.index = val & 3,
            (0, 1) => self.command(val),
            (0, 2) => {
                if self.param_fifo.len() < 16 {
                    self.param_fifo.push(val);
                }
            }
            (0, 3) => {
                // HCHPCTL
                if (val & 0x80) != 0 && self.reading {
                    // BFRD：数据请求
                    if self.data_pos >= self.data.len() {
                        self.prepare_sector();
                    }
                }
            }
            (1, 2) => self.irq_enable = val & 0x1F,
            (1, 3) => {
                // HCLRCTL
                if (val & 0x07) != 0 {
                    self.ack_irq();
                }
                if (val & 0x40) != 0 {
                    self.param_fifo.clear();
                }
            }
            _ => {}
        }
    }

    fn prepare_sector(&mut self) {
        self.data.clear();
        self.data_pos = 0;
        let Some(disc) = self.disc.as_ref() else { return };
        if self.raw_data {
            let mut raw = [0u8; SECTOR_RAW];
            if disc.read_raw_sector(self.sector, &mut raw) {
                // 0x924 字节：跳过 12 字节同步头
                self.data.extend_from_slice(&raw[12..12 + 2340]);
            }
        } else {
            let mut user = [0u8; SECTOR_USER];
            if disc.read_user_sector(self.sector, &mut user) {
                self.data.extend_from_slice(&user);
            }
        }
    }

    // ------------------------------------------------------------------
    // 命令处理
    // ------------------------------------------------------------------

    fn command(&mut self, cmd: u8) {
        let params = std::mem::take(&mut self.param_fifo);
        let stat = self.status_byte();
        match cmd {
            0x01 => {
                // Getstat / Nop
                self.push_irq(3, &[stat]);
            }
            0x02 => {
                // Setloc：分、秒、帧（BCD）
                if params.len() >= 3 {
                    let m = bcd(params[0]) as u32;
                    let s = bcd(params[1]) as u32;
                    let f = bcd(params[2]) as u32;
                    let lba = (m * 60 + s) * 75 + f;
                    self.setloc_lba = lba.saturating_sub(150);
                }
                self.push_irq(3, &[stat]);
            }
            0x03 | 0x04 | 0x05 => {
                // Play / Forward / Backward：仅返回状态
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat]);
            }
            0x06 | 0x1B => {
                // ReadN / ReadS
                self.push_irq(3, &[stat]);
                if self.disc.is_none() {
                    self.push_irq(5, &[stat | 0x01, 0x80]);
                    return;
                }
                self.sector = self.setloc_lba;
                self.reading = true;
                self.raw_data = (self.mode & 0x20) != 0;
                self.prepare_sector();
                self.push_irq(1, &[self.status_byte()]);
            }
            0x07 => {
                // MotorOn
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat]);
            }
            0x08 | 0x09 => {
                // Stop / Pause
                self.reading = false;
                self.data.clear();
                self.data_pos = 0;
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat]);
            }
            0x0A => {
                // Init
                self.mode = 0x20;
                self.reading = false;
                self.data.clear();
                self.data_pos = 0;
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat]);
            }
            0x0B => {
                self.muted = true;
                self.push_irq(3, &[stat]);
            }
            0x0C => {
                self.muted = false;
                self.push_irq(3, &[stat]);
            }
            0x0D => {
                // Setfilter
                self.push_irq(3, &[stat]);
            }
            0x0E => {
                // Setmode
                if let Some(m) = params.first() {
                    self.mode = *m;
                }
                self.push_irq(3, &[stat]);
            }
            0x0F => {
                // Getparam：stat, mode, 0, file, channel
                self.push_irq(3, &[stat, self.mode, 0, 0, 0]);
            }
            0x10 => {
                // GetlocL
                let lba = self.setloc_lba + 150;
                let m = (lba / (60 * 75)) % 100;
                let s = (lba / 75) % 60;
                let f = lba % 75;
                let resp = [to_bcd(m as u8), to_bcd(s as u8), to_bcd(f as u8), self.mode, 0, 0, 0, 0];
                self.push_irq(3, &resp);
            }
            0x11 => {
                // GetlocP：track, index, rel mm:ss:ff, abs mm:ss:ff
                let lba = self.setloc_lba + 150;
                let am = (lba / (60 * 75)) % 100;
                let asec = (lba / 75) % 60;
                let af = lba % 75;
                let resp = [
                    0x01, 0x01, to_bcd(am as u8), to_bcd(asec as u8), to_bcd(af as u8),
                    to_bcd(am as u8), to_bcd(asec as u8), to_bcd(af as u8),
                ];
                self.push_irq(3, &resp);
            }
            0x13 => {
                // GetTN：首轨、末轨
                self.push_irq(3, &[stat, 0x01, 0x01]);
            }
            0x14 => {
                // GetTD(track)：track=0 返回盘尾时间
                let track = params.first().copied().unwrap_or(0);
                if track == 0 {
                    let total = self.disc.as_ref().map(|d| d.sector_count).unwrap_or(0) + 150;
                    let m = (total / (60 * 75)) % 100;
                    let s = (total / 75) % 60;
                    self.push_irq(3, &[stat, to_bcd(m as u8), to_bcd(s as u8)]);
                } else {
                    self.push_irq(3, &[stat, 0, 2]);
                }
            }
            0x15 | 0x16 => {
                // SeekL / SeekP
                self.sector = self.setloc_lba;
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat]);
            }
            0x19 => {
                // Test
                let sub = params.first().copied().unwrap_or(0);
                match sub {
                    0x20 => self.push_irq(3, &[0x99, 0x01, 0x01, 0x01]),
                    0x21 => self.push_irq(3, &[0x00]),
                    0x22 => self.push_irq(3, b"for U/C"),
                    _ => self.push_irq(3, &[stat]),
                }
            }
            0x1A => {
                // GetID：先确认，再完成（授权 Mode2 光盘）
                self.push_irq(3, &[stat]);
                self.push_irq(2, &[stat, 0x00, 0x20, 0x00, b'S', b'C', b'E', b'A']);
            }
            0x1C => {
                self.push_irq(3, &[stat]);
            }
            _ => {
                self.push_irq(5, &[0x11, 0x40]);
            }
        }
        let _ = self.subchannel;
    }

    // ------------------------------------------------------------------
    // 即时存档（光盘镜像本身不序列化，恢复后保留原有光盘）
    // ------------------------------------------------------------------

    pub fn save(&self, w: &mut corememo_core::StateWriter) {
        w.u8(self.index);
        w.u32(self.param_fifo.len() as u32);
        for b in &self.param_fifo {
            w.u8(*b);
        }
        w.u32(self.response_fifo.len() as u32);
        for b in &self.response_fifo {
            w.u8(*b);
        }
        w.u32(self.irq_queue.len() as u32);
        for ev in &self.irq_queue {
            w.u8(ev.kind);
            w.u32(ev.response.len() as u32);
            for b in &ev.response {
                w.u8(*b);
            }
        }
        w.u8(self.current_irq);
        w.u8(self.irq_enable);
        w.u8(self.status);
        w.u8(self.mode);
        w.u32(self.sector);
        w.u32(self.setloc_lba);
        w.bool(self.reading);
        w.bool(self.muted);
        w.u32(self.data.len() as u32);
        for b in &self.data {
            w.u8(*b);
        }
        w.u32(self.data_pos as u32);
        w.bool(self.raw_data);
        w.bytes(&self.subchannel);
        w.bool(self.irq_line);
    }

    pub fn load(&mut self, r: &mut corememo_core::StateReader) -> Result<(), corememo_core::CoreError> {
        self.index = r.u8()?;
        let n = r.u32()? as usize;
        let b = r.bytes(n)?;
        self.param_fifo = b.to_vec();
        let n = r.u32()? as usize;
        let b = r.bytes(n)?;
        self.response_fifo = b.iter().copied().collect();
        let n = r.u32()? as usize;
        self.irq_queue.clear();
        for _ in 0..n {
            let kind = r.u8()?;
            let len = r.u32()? as usize;
            let resp = r.bytes(len)?.to_vec();
            self.irq_queue.push_back(IrqEvent { kind, response: resp });
        }
        self.current_irq = r.u8()?;
        self.irq_enable = r.u8()?;
        self.status = r.u8()?;
        self.mode = r.u8()?;
        self.sector = r.u32()?;
        self.setloc_lba = r.u32()?;
        self.reading = r.bool()?;
        self.muted = r.bool()?;
        let n = r.u32()? as usize;
        let b = r.bytes(n)?;
        self.data = b.to_vec();
        self.data_pos = r.u32()? as usize;
        self.raw_data = r.bool()?;
        let sub = r.bytes(8)?;
        self.subchannel.copy_from_slice(sub);
        self.irq_line = r.bool()?;
        Ok(())
    }
}

fn bcd(v: u8) -> u8 {
    (v >> 4) * 10 + (v & 0xF)
}

fn to_bcd(v: u8) -> u8 {
    ((v / 10) << 4) | (v % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_random_bytes() {
        assert!(Disc::parse(vec![0u8; 4096]).is_err());
    }

    #[test]
    fn getstat_irq_and_response() {
        let mut cd = CdRom::new();
        cd.irq_enable = 0x1F;
        cd.write8(0, 0);
        cd.write8(1, 0x01); // Getstat
        assert!(cd.irq_line());
        // HINTSTS bank1
        cd.write8(0, 1);
        assert_eq!(cd.read8(3) & 7, 3);
        // 响应在 0x1801
        cd.write8(0, 0);
        assert_eq!(cd.read8(1) & 0x22, 0x02);
        // 确认中断
        cd.write8(0, 1);
        cd.write8(3, 0x07);
        assert!(!cd.irq_line());
    }
}
