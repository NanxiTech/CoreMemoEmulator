//! 2C02 PPU。
//!
//! 时序：逐 dot 推进（341 dot × 262 扫描线，NTSC），寄存器语义与 vblank / NMI / sprite 0 hit
//! 都按 dot 触发；像素生成采用“扫描线开始时按当前 loopy 寄存器整体渲染一行”的方式，
//! 在保证滚动、精灵、优先级、裁剪、灰度和强调色正确的前提下大幅简化了移位寄存器逻辑。

use crate::cart::Cart;
use crate::palette::{apply_emphasis, NES_PALETTE};
use corememo_core::{CoreError, StateReader, StateWriter};

pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 240;

/// 单条扫描线上参与显示的精灵（已取好图案行）。
struct SpriteLine {
    orig: u8,
    x: u8,
    attr: u8,
    lo: u8,
    hi: u8,
}

#[derive(Clone)]
pub struct Ppu {
    pub ctrl: u8,
    pub mask: u8,
    pub status: u8,
    pub oam_addr: u8,
    pub oam: [u8; 256],
    pub v: u16,
    pub t: u16,
    pub fine_x: u8,
    pub w: bool,
    pub read_buffer: u8,
    pub open_bus: u8,
    /// 名称表 RAM：2KB；FourScreen 卡带使用 4KB。
    pub vram: Vec<u8>,
    pub palette: [u8; 32],
    /// 0..=261
    pub scanline: u16,
    /// 0..=340
    pub dot: u16,
    pub odd_frame: bool,
    pub nmi_line: bool,
    pub nmi_latch: bool,
    pub frame_complete: bool,
    /// 需要外层调用 `Cart::scanline_clock_at`（MMC3 / MMC5 的扫描线 IRQ 计数）。
    pub scanline_clock_pending: bool,
    /// 触发 `scanline_clock_pending` 的扫描线号。
    pub scanline_clock_line: u16,
    /// 当前扫描线 sprite 0 命中点（dot 1..=256）。
    hit_dot: Option<u16>,
}

impl Ppu {
    pub fn new(four_screen: bool) -> Self {
        Self {
            ctrl: 0,
            mask: 0,
            status: 0,
            oam_addr: 0,
            oam: [0; 256],
            v: 0,
            t: 0,
            fine_x: 0,
            w: false,
            read_buffer: 0,
            open_bus: 0,
            vram: vec![0; if four_screen { 4096 } else { 2048 }],
            palette: [0; 32],
            scanline: 0,
            dot: 0,
            odd_frame: false,
            nmi_line: false,
            nmi_latch: false,
            frame_complete: false,
            scanline_clock_pending: false,
            scanline_clock_line: 0,
            hit_dot: None,
        }
    }

    pub fn reset(&mut self) {
        let four = self.vram.len() == 4096;
        *self = Self::new(four);
    }

    #[inline]
    pub fn rendering_enabled(&self) -> bool {
        self.mask & 0x18 != 0
    }

    #[inline]
    fn update_nmi(&mut self) {
        let line = (self.status & 0x80 != 0) && (self.ctrl & 0x80 != 0);
        if line && !self.nmi_line {
            self.nmi_latch = true;
        }
        self.nmi_line = line;
    }

    pub fn take_nmi(&mut self) -> bool {
        let v = self.nmi_latch;
        self.nmi_latch = false;
        v
    }

    // ------------------------------------------------------------------
    // 寄存器接口
    // ------------------------------------------------------------------

    pub fn read_register(&mut self, reg: u16, cart: &mut Cart) -> u8 {
        match reg & 7 {
            2 => {
                let r = (self.status & 0xE0) | (self.open_bus & 0x1F);
                self.open_bus = r;
                self.status &= !0x80;
                self.w = false;
                self.update_nmi();
                r
            }
            4 => {
                let v = self.oam[self.oam_addr as usize];
                self.open_bus = v;
                v
            }
            7 => {
                let addr = self.v & 0x3FFF;
                let r = if addr >= 0x3F00 {
                    let p = self.palette_read(addr);
                    self.read_buffer = self.ppu_mem_read(addr.wrapping_sub(0x1000), cart);
                    p
                } else {
                    let buffered = self.read_buffer;
                    self.read_buffer = self.ppu_mem_read(addr, cart);
                    buffered
                };
                self.open_bus = r;
                let inc = if self.ctrl & 0x04 != 0 { 32 } else { 1 };
                self.v = self.v.wrapping_add(inc) & 0x7FFF;
                r
            }
            _ => self.open_bus,
        }
    }

    pub fn write_register(&mut self, reg: u16, val: u8, cart: &mut Cart) {
        self.open_bus = val;
        match reg & 7 {
            0 => {
                self.ctrl = val;
                self.t = (self.t & !0x0C00) | (((val & 0x03) as u16) << 10);
                self.update_nmi();
            }
            1 => {
                self.mask = val;
            }
            3 => {
                self.oam_addr = val;
            }
            4 => {
                self.oam[self.oam_addr as usize] = val;
                self.oam_addr = self.oam_addr.wrapping_add(1);
            }
            5 => {
                if !self.w {
                    self.t = (self.t & !0x001F) | ((val as u16) >> 3);
                    self.fine_x = val & 0x07;
                    self.w = true;
                } else {
                    self.t = (self.t & !0x73E0)
                        | (((val & 0x07) as u16) << 12)
                        | (((val & 0xF8) as u16) << 2);
                    self.w = false;
                }
            }
            6 => {
                if !self.w {
                    self.t = (self.t & 0x00FF) | (((val & 0x3F) as u16) << 8);
                    self.w = true;
                } else {
                    self.t = (self.t & 0xFF00) | val as u16;
                    self.v = self.t;
                    self.w = false;
                }
            }
            7 => {
                let addr = self.v & 0x3FFF;
                self.ppu_mem_write(addr, val, cart);
                let inc = if self.ctrl & 0x04 != 0 { 32 } else { 1 };
                self.v = self.v.wrapping_add(inc) & 0x7FFF;
            }
            _ => {}
        }
    }

    /// OAM DMA：从 CPU 读出的 256 字节写入 OAM（从当前 OAMADDR 开始回绕）。
    pub fn write_oam_dma(&mut self, data: &[u8; 256]) {
        for (i, &b) in data.iter().enumerate() {
            self.oam[self.oam_addr.wrapping_add(i as u8) as usize] = b;
        }
    }

    fn palette_index(addr: u16) -> usize {
        let mut idx = (addr & 0x1F) as usize;
        // $3F10/$3F14/$3F18/$3F1C 是 $3F00/$3F04/$3F08/$3F0C 的镜像
        if idx & 0x13 == 0x10 {
            idx &= !0x10;
        }
        idx
    }

    fn palette_read(&self, addr: u16) -> u8 {
        self.palette[Self::palette_index(addr)] & 0x3F
    }

    fn palette_write(&mut self, addr: u16, val: u8) {
        self.palette[Self::palette_index(addr)] = val & 0x3F;
    }

    fn ppu_mem_read(&mut self, addr: u16, cart: &mut Cart) -> u8 {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            cart.ppu_read(addr)
        } else if addr < 0x3F00 {
            cart.nt_read(addr, &self.vram)
        } else {
            self.palette_read(addr)
        }
    }

    fn ppu_mem_write(&mut self, addr: u16, val: u8, cart: &mut Cart) {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            cart.ppu_write(addr, val);
        } else if addr < 0x3F00 {
            cart.nt_write(addr, val, &mut self.vram);
        } else {
            self.palette_write(addr, val);
        }
    }

    // ------------------------------------------------------------------
    // 逐 dot 推进
    // ------------------------------------------------------------------

    pub fn step(&mut self, cart: &mut Cart, fb: &mut [u32]) {
        if self.dot == 0 {
            self.begin_line(cart, fb);
        }

        // 奇数帧开启渲染时预渲染行跳过最后一个 dot
        if self.scanline == 261 && self.dot == 339 && self.odd_frame && self.rendering_enabled() {
            self.dot = 340;
        }
        self.dot += 1;
        if self.dot >= 341 {
            self.dot = 0;
            self.scanline += 1;
            if self.scanline >= 262 {
                self.scanline = 0;
                self.odd_frame = !self.odd_frame;
                self.frame_complete = true;
            }
        }

        // vblank 置位
        if self.scanline == 241 && self.dot == 1 {
            self.status |= 0x80;
            self.update_nmi();
        }

        // sprite 0 hit
        if let Some(hd) = self.hit_dot {
            if self.scanline < 240 && self.dot == hd {
                self.status |= 0x40;
                self.hit_dot = None;
            }
        }
    }

    fn begin_line(&mut self, cart: &mut Cart, fb: &mut [u32]) {
        match self.scanline {
            261 => {
                // 预渲染行：清除 vblank / sprite0 / overflow 标志，并把 t 复制到 v
                self.status &= !0xE0;
                self.update_nmi();
                self.hit_dot = None;
                if self.rendering_enabled() {
                    self.v = self.t;
                }
            }
            0 => {
                if self.rendering_enabled() {
                    self.scanline_clock_pending = true;
                    self.scanline_clock_line = 0;
                    self.render_line(cart, fb, 0);
                } else {
                    self.render_blank_line(fb, 0);
                }
            }
            1..=239 => {
                if self.rendering_enabled() {
                    self.inc_y();
                    self.scanline_clock_pending = true;
                    self.scanline_clock_line = self.scanline;
                    self.render_line(cart, fb, self.scanline as usize);
                } else {
                    self.render_blank_line(fb, self.scanline as usize);
                }
            }
            240 => {
                if self.rendering_enabled() {
                    self.inc_y();
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn inc_y(&mut self) {
        let mut v = self.v;
        if v & 0x7000 != 0x7000 {
            v += 0x1000;
        } else {
            v &= !0x7000;
            let mut y = (v & 0x03E0) >> 5;
            if y == 29 {
                y = 0;
                v ^= 0x0800;
            } else if y == 31 {
                y = 0;
            } else {
                y += 1;
            }
            v = (v & !0x03E0) | (y << 5);
        }
        self.v = v;
    }

    #[inline]
    fn inc_coarse_x(v: &mut u16) {
        if *v & 0x001F == 31 {
            *v &= !0x001F;
            *v ^= 0x0400;
        } else {
            *v += 1;
        }
    }

    /// 渲染关闭时：若 v 指向调色板区域则显示对应颜色，否则显示背景色。
    fn render_blank_line(&mut self, fb: &mut [u32], line: usize) {
        let mut c = self.palette[0] & 0x3F;
        if self.v & 0x3F00 == 0x3F00 {
            c = self.palette_read(self.v);
        }
        if self.mask & 0x01 != 0 {
            c &= 0x30;
        }
        let mut px = NES_PALETTE[c as usize];
        let emphasis = (self.mask >> 5) & 0x07;
        if emphasis != 0 {
            px = apply_emphasis(px, emphasis);
        }
        let start = line * WIDTH;
        fb[start..start + WIDTH].fill(px);
    }

    fn render_line(&mut self, cart: &Cart, fb: &mut [u32], line: usize) {
        let bg_enabled = self.mask & 0x08 != 0;
        let spr_enabled = self.mask & 0x10 != 0;
        let bg_left = self.mask & 0x02 != 0;
        let spr_left = self.mask & 0x04 != 0;
        let greyscale = self.mask & 0x01 != 0;
        let emphasis = (self.mask >> 5) & 0x07;
        let bg_base: u16 = if self.ctrl & 0x10 != 0 { 0x1000 } else { 0x0000 };
        let spr_base: u16 = if self.ctrl & 0x08 != 0 { 0x1000 } else { 0x0000 };
        let spr_height: i32 = if self.ctrl & 0x20 != 0 { 16 } else { 8 };
        let eight_by_sixteen = spr_height == 16;

        // ---------------- 背景 ----------------
        let mut bg_idx = [0u8; WIDTH];
        let mut bg_pal = [0u8; WIDTH];
        if bg_enabled {
            let mut rv = (self.v & 0x7BE0) | (self.t & 0x041F);
            let fine_x = (self.fine_x & 7) as usize;
            for tile in 0..33usize {
                let nt_addr = 0x2000 | (rv & 0x0FFF);
                let tile_idx = cart.nt_read(nt_addr, &self.vram);
                // MMC5 扩展属性模式：调色板与 4KB CHR 银行来自 ExRAM
                let ext = cart.mmc5_ext_attr(rv & 0x03FF);
                let pal = if let Some(e) = ext {
                    (e >> 6) & 0x03
                } else {
                    let at_addr =
                        0x23C0 | (rv & 0x0C00) | ((rv >> 4) & 0x38) | ((rv >> 2) & 0x07);
                    let at_byte = cart.nt_read(at_addr, &self.vram);
                    let shift = ((rv >> 4) & 4) | (rv & 2);
                    (at_byte >> shift) & 0x03
                };
                let fine_y = (rv >> 12) & 7;
                let pat_addr = bg_base + tile_idx as u16 * 16 + fine_y;
                let lo = cart.ppu_read_bg(pat_addr, eight_by_sixteen, ext);
                let hi = cart.ppu_read_bg(pat_addr + 8, eight_by_sixteen, ext);
                for p in 0..8usize {
                    let x = tile * 8 + p;
                    if x < fine_x {
                        continue;
                    }
                    let sx = x - fine_x;
                    if sx >= WIDTH {
                        break;
                    }
                    let bit = 7 - p;
                    let idx = ((lo >> bit) & 1) | (((hi >> bit) & 1) << 1);
                    bg_idx[sx] = idx;
                    bg_pal[sx] = pal;
                }
                Self::inc_coarse_x(&mut rv);
            }
        }

        // ---------------- 精灵评估 ----------------
        let mut sprites: [SpriteLine; 8] = [
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
            SpriteLine { orig: 0, x: 0, attr: 0, lo: 0, hi: 0 },
        ];
        let mut count = 0usize;
        if spr_enabled {
            for i in 0..64usize {
                let y = self.oam[i * 4] as i32;
                let row = line as i32 - (y + 1);
                if row < 0 || row >= spr_height {
                    continue;
                }
                if count == 8 {
                    self.status |= 0x20; // sprite overflow
                    break;
                }
                let tile = self.oam[i * 4 + 1];
                let attr = self.oam[i * 4 + 2];
                let x = self.oam[i * 4 + 3];
                // 垂直翻转作用于整个精灵（8x16 时上下两块一起翻转）
                let row = if attr & 0x80 != 0 { spr_height - 1 - row } else { row };
                let (bank, tile_idx) = if spr_height == 16 {
                    let bank = (tile & 1) as u16 * 0x1000;
                    let mut t = tile & 0xFE;
                    if row >= 8 {
                        t = t.wrapping_add(1);
                    }
                    (bank, t)
                } else {
                    (spr_base, tile)
                };
                let addr = bank + tile_idx as u16 * 16 + (row & 7) as u16;
                let lo = cart.ppu_read_sprite(addr, eight_by_sixteen);
                let hi = cart.ppu_read_sprite(addr + 8, eight_by_sixteen);
                sprites[count] = SpriteLine { orig: i as u8, x, attr, lo, hi };
                count += 1;
            }
        }

        // ---------------- 合成 ----------------
        let backdrop = self.palette[0] & 0x3F;
        let mut hit_dot: Option<u16> = None;

        for x in 0..WIDTH {
            let bg_visible =
                bg_enabled && (bg_left || x >= 8) && bg_idx[x] != 0;
            let bg_color =
                (bg_pal[x] as usize) * 4 + bg_idx[x] as usize;

            let mut spr_color: Option<usize> = None;
            let mut spr_behind = false;
            let mut spr0_opaque = false;

            if spr_enabled {
                for s in &sprites[..count] {
                    let dx = x as i32 - s.x as i32;
                    if dx < 0 || dx >= 8 {
                        continue;
                    }
                    // attr bit6：水平翻转（置位时图案左右镜像：屏幕第 dx 列取图案第 7-dx 列）
                    let p = if s.attr & 0x40 != 0 { 7 - dx as usize } else { dx as usize };
                    let bit = 7 - p;
                    let idx = (((s.lo >> bit) & 1) | (((s.hi >> bit) & 1) << 1)) as usize;
                    if idx == 0 {
                        continue;
                    }
                    if s.orig == 0 {
                        spr0_opaque = true;
                    }
                    if spr_color.is_none() && (spr_left || x >= 8) {
                        spr_color = Some(0x10 + (s.attr as usize & 0x03) * 4 + idx);
                        spr_behind = s.attr & 0x20 != 0;
                    }
                }
            }

            // sprite 0 hit：背景与 sprite 0 同时不透明、都未被左边界裁剪、且 x != 255
            if hit_dot.is_none()
                && spr0_opaque
                && bg_visible
                && (spr_left || x >= 8)
                && x != 255
            {
                hit_dot = Some(x as u16 + 1);
            }

            let color_idx = if bg_visible {
                match spr_color {
                    Some(sc) if !spr_behind => sc,
                    _ => bg_color,
                }
            } else {
                spr_color.unwrap_or(0)
            };

            let mut c = if color_idx == 0 { backdrop } else { self.palette[color_idx] & 0x3F };
            if greyscale {
                c &= 0x30;
            }
            let mut px = NES_PALETTE[c as usize];
            if emphasis != 0 {
                px = apply_emphasis(px, emphasis);
            }
            fb[line * WIDTH + x] = px;
        }

        self.hit_dot = hit_dot;
    }

    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.ctrl);
        w.u8(self.mask);
        w.u8(self.status);
        w.u8(self.oam_addr);
        w.bytes(&self.oam);
        w.u16(self.v);
        w.u16(self.t);
        w.u8(self.fine_x);
        w.bool(self.w);
        w.u8(self.read_buffer);
        w.u8(self.open_bus);
        w.bytes(&self.vram);
        w.bytes(&self.palette);
        w.u16(self.scanline);
        w.u16(self.dot);
        w.bool(self.odd_frame);
        w.bool(self.nmi_line);
        w.bool(self.nmi_latch);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.ctrl = r.u8()?;
        self.mask = r.u8()?;
        self.status = r.u8()?;
        self.oam_addr = r.u8()?;
        self.oam.copy_from_slice(r.bytes(256)?);
        self.v = r.u16()?;
        self.t = r.u16()?;
        self.fine_x = r.u8()?;
        self.w = r.bool()?;
        self.read_buffer = r.u8()?;
        self.open_bus = r.u8()?;
        let vram_len = self.vram.len();
        let vram = r.bytes(vram_len)?;
        self.vram.copy_from_slice(vram);
        self.palette.copy_from_slice(r.bytes(32)?);
        self.scanline = r.u16()?;
        self.dot = r.u16()?;
        self.odd_frame = r.bool()?;
        self.nmi_line = r.bool()?;
        self.nmi_latch = r.bool()?;
        self.frame_complete = false;
        self.scanline_clock_pending = false;
        self.hit_dot = None;
        Ok(())
    }
}
