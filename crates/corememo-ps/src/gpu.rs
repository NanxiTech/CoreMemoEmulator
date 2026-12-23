//! PS1 GPU：1MB VRAM（1024×512×16bit）、GP0 绘制命令队列、GP1 显示控制与软件光栅化。
//!
//! 支持：快速填充、纯色 / Gouraud / 纹理（4/8/15bit + CLUT）多边形与四边形、直线 / 折线、
//! 可变与固定尺寸矩形（精灵）、VRAM 互拷 / CPU 读写、绘制区域 / 偏移 / 纹理窗口 / 半透明 / Mask。

pub const VRAM_WIDTH: usize = 1024;
pub const VRAM_HEIGHT: usize = 512;
/// 输出画面尺寸（固定 320×240，与大多数 PS1 游戏一致）。
pub const SCREEN_W: usize = 320;
pub const SCREEN_H: usize = 240;

#[derive(Clone, Copy)]
struct Vertex {
    x: i32,
    y: i32,
    r: i32,
    g: i32,
    b: i32,
    u: i32,
    v: i32,
}

#[derive(Clone, Copy)]
struct DrawCtx {
    tex: bool,
    raw: bool,
    semi: bool,
    tpage: u32,
    clut: u32,
}

struct VramWrite {
    x: u32,
    y: u32,
    total: usize,
    written: usize,
    has_half: bool,
}

struct VramRead {
    data: Vec<u16>,
    pos: usize,
}

pub struct Gpu {
    pub vram: Vec<u16>,
    pending: Vec<u32>,
    need: usize,
    polyline: bool,
    vram_write: Option<VramWrite>,
    vram_read: Option<VramRead>,

    // 绘制属性（GP0(E1..E6)）
    tex_page: u32,
    tex_window: u32,
    draw_left: i32,
    draw_top: i32,
    draw_right: i32,
    draw_bottom: i32,
    offset_x: i32,
    offset_y: i32,
    mask_set: bool,
    mask_check: bool,

    // 显示控制（GP1）
    display_enabled: bool,
    display_start_x: u32,
    display_start_y: u32,
    display_h: (u32, u32),
    display_v: (u32, u32),
    display_mode: u32,
    dma_direction: u32,
    read_reg: u32,
    irq: bool,
}

impl Default for Gpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Gpu {
    pub fn new() -> Self {
        let mut g = Self {
            vram: vec![0; VRAM_WIDTH * VRAM_HEIGHT],
            pending: Vec::with_capacity(16),
            need: 0,
            polyline: false,
            vram_write: None,
            vram_read: None,
            tex_page: 0,
            tex_window: 0,
            draw_left: 0,
            draw_top: 0,
            draw_right: 0,
            draw_bottom: 0,
            offset_x: 0,
            offset_y: 0,
            mask_set: false,
            mask_check: false,
            display_enabled: false,
            display_start_x: 0,
            display_start_y: 0,
            display_h: (0x200, 0xC00),
            display_v: (0x10, 0x100),
            display_mode: 0,
            dma_direction: 0,
            read_reg: 0,
            irq: false,
        };
        g.reset();
        g
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.need = 0;
        self.polyline = false;
        self.vram_write = None;
        self.vram_read = None;
        self.tex_page = 0;
        self.tex_window = 0;
        self.draw_left = 0;
        self.draw_top = 0;
        self.draw_right = 0;
        self.draw_bottom = 0;
        self.offset_x = 0;
        self.offset_y = 0;
        self.mask_set = false;
        self.mask_check = false;
        self.display_enabled = false;
        self.display_start_x = 0;
        self.display_start_y = 0;
        self.display_h = (0x200, 0xC00);
        self.display_v = (0x10, 0x100);
        self.display_mode = 0;
        self.dma_direction = 0;
        self.read_reg = 0;
        self.irq = false;
    }

    /// 取走 GPU IRQ1 事件（GP0 1Fh）。
    pub fn take_irq(&mut self) -> bool {
        let v = self.irq;
        self.irq = false;
        v
    }

    pub fn irq_pending(&self) -> bool {
        self.irq
    }

    // ------------------------------------------------------------------
    // 寄存器接口
    // ------------------------------------------------------------------

    pub fn read_status(&self) -> u32 {
        let mut s = 0u32;
        s |= self.tex_page & 0x1FFF;
        s |= (self.tex_page >> 11) & 1 << 15;
        if self.irq {
            s |= 1 << 24;
        }
        s |= 1 << 26; // ready to receive command
        s |= 1 << 28; // ready to receive VRAM data
        if self.vram_read.is_some() {
            s |= 1 << 27;
        }
        s |= (self.dma_direction & 3) << 29;
        // 显示模式位
        let m = self.display_mode;
        s |= (m & 0x3) << 17;
        s |= ((m >> 2) & 1) << 19;
        s |= ((m >> 3) & 1) << 20;
        s |= ((m >> 4) & 1) << 21;
        s |= ((m >> 5) & 1) << 22;
        s |= ((m >> 6) & 1) << 16;
        s |= ((m >> 7) & 1) << 14;
        if !self.display_enabled {
            s |= 1 << 23;
        }
        s
    }

    pub fn read_gp0(&mut self) -> u32 {
        if let Some(r) = self.vram_read.as_mut() {
            let lo = r.data.get(r.pos).copied().unwrap_or(0) as u32;
            let hi = r.data.get(r.pos + 1).copied().unwrap_or(0) as u32;
            r.pos += 2;
            if r.pos >= r.data.len() {
                self.vram_read = None;
            }
            return lo | (hi << 16);
        }
        self.read_reg
    }

    pub fn write_gp1(&mut self, v: u32) {
        let cmd = (v >> 24) & 0xFF;
        match cmd {
            0x00 => {
                self.reset();
            }
            0x01 => {
                self.pending.clear();
                self.need = 0;
                self.polyline = false;
                self.vram_write = None;
            }
            0x02 => {
                self.irq = false;
            }
            0x03 => {
                self.display_enabled = (v & 1) == 0;
            }
            0x04 => {
                self.dma_direction = v & 3;
            }
            0x05 => {
                self.display_start_x = v & 0x3FF;
                self.display_start_y = (v >> 10) & 0x1FF;
            }
            0x06 => {
                self.display_h = (v & 0xFFF, (v >> 12) & 0xFFF);
            }
            0x07 => {
                self.display_v = (v & 0x3FF, (v >> 10) & 0x3FF);
            }
            0x08 => {
                self.display_mode = v & 0xFF;
            }
            0x10..=0x1F => {
                let idx = v & 0xFF;
                self.read_reg = match idx {
                    2 => self.tex_window,
                    3 => (self.draw_left as u32 & 0x3FF) | ((self.draw_top as u32 & 0x1FF) << 10),
                    4 => (self.draw_right as u32 & 0x3FF) | ((self.draw_bottom as u32 & 0x1FF) << 10),
                    5 => ((self.offset_x as u32) & 0x7FF) | (((self.offset_y as u32) & 0x7FF) << 11),
                    7 => 2, // GPU v2
                    _ => self.read_reg,
                };
            }
            _ => {}
        }
    }

    pub fn write_gp0(&mut self, v: u32) {
        // 正在接收 CPU→VRAM 数据
        if let Some(w) = self.vram_write.as_mut() {
            let halves = [v as u16, (v >> 16) as u16];
            let mut finished = false;
            for h in halves {
                if w.written >= w.total {
                    break;
                }
                let px = (w.x + (w.written as u32 % 1024)) & 0x3FF;
                let py = (w.y + (w.written as u32 / 1024)) & 0x1FF;
                let idx = py as usize * VRAM_WIDTH + px as usize;
                let mut val = h;
                if self.mask_set {
                    val |= 0x8000;
                }
                if self.mask_check && (self.vram[idx] & 0x8000) != 0 {
                    // 屏蔽区域跳过
                } else {
                    self.vram[idx] = val;
                }
                w.written += 1;
                if w.written >= w.total {
                    finished = true;
                }
            }
            if finished {
                self.vram_write = None;
            }
            return;
        }

        if self.need == 0 {
            self.start_command(v);
            return;
        }

        self.pending.push(v);
        if self.polyline {
            if self.pending.len() >= 4 && (v & 0xF000_F000) == 0x5000_5000 {
                let cmd = self.pending.remove(0);
                self.pending.pop();
                let words = std::mem::take(&mut self.pending);
                self.polyline = false;
                self.need = 0;
                self.exec_line(cmd, &words);
            }
            return;
        }
        if self.pending.len() >= self.need {
            let words = std::mem::take(&mut self.pending);
            self.need = 0;
            self.exec(words);
        }
    }

    fn start_command(&mut self, v: u32) {
        let op = (v >> 24) & 0xFF;
        match op {
            0x00 | 0x01 => {}
            0x02 => {
                self.pending.clear();
                self.pending.push(v);
                self.need = 3;
            }
            0x1F => {
                self.irq = true;
            }
            0x20..=0x3F => {
                let gouraud = (op & 0x10) != 0;
                let tex = (op & 0x04) != 0;
                let quad = (op & 0x08) != 0;
                let verts = if quad { 4 } else { 3 };
                let mut n = 1usize;
                for i in 0..verts {
                    if gouraud && i > 0 {
                        n += 1;
                    }
                    n += 1;
                    if tex {
                        n += 1;
                    }
                }
                self.pending.clear();
                self.pending.push(v);
                self.need = n;
            }
            0x40..=0x5F => {
                let gouraud = (op & 0x10) != 0;
                let polyline = (op & 0x08) != 0;
                self.pending.clear();
                self.pending.push(v);
                if polyline {
                    self.polyline = true;
                    self.need = usize::MAX;
                } else {
                    self.need = if gouraud { 5 } else { 3 };
                }
            }
            0x60..=0x7F => {
                let tex = (op & 0x04) != 0;
                let siz = (op >> 3) & 3;
                let mut n = 2usize; // cmd + xy
                if tex {
                    n += 1;
                }
                if siz == 0 {
                    n += 1;
                }
                self.pending.clear();
                self.pending.push(v);
                self.need = n;
            }
            0x80..=0x9F => {
                self.pending.clear();
                self.pending.push(v);
                self.need = 4;
            }
            0xA0..=0xBF | 0xC0..=0xDF => {
                self.pending.clear();
                self.pending.push(v);
                self.need = 3;
            }
            0xE1..=0xE6 => {
                self.exec_attr(op, v);
            }
            _ => {}
        }
    }

    fn exec_attr(&mut self, op: u32, v: u32) {
        match op {
            0xE1 => self.tex_page = v & 0xFFFF,
            0xE2 => self.tex_window = v & 0xFFFFF,
            0xE3 => {
                self.draw_left = (v & 0x3FF) as i32;
                self.draw_top = ((v >> 10) & 0x1FF) as i32;
            }
            0xE4 => {
                self.draw_right = (v & 0x3FF) as i32;
                self.draw_bottom = ((v >> 10) & 0x1FF) as i32;
            }
            0xE5 => {
                self.offset_x = sign11(v & 0x7FF);
                self.offset_y = sign11((v >> 11) & 0x7FF);
            }
            0xE6 => {
                self.mask_set = (v & 1) != 0;
                self.mask_check = (v & 2) != 0;
            }
            _ => {}
        }
    }

    fn exec(&mut self, words: Vec<u32>) {
        let op = (words[0] >> 24) & 0xFF;
        match op {
            0x02 => self.exec_fill(&words),
            0x20..=0x3F => self.exec_polygon(&words),
            0x60..=0x7F => self.exec_rect(&words),
            0x80..=0x9F => self.exec_vram_copy(&words),
            0xA0..=0xBF => {
                let x = words[1] & 0xFFFF;
                let y = (words[1] >> 16) & 0xFFFF;
                let w = words[2] & 0xFFFF;
                let h = (words[2] >> 16) & 0xFFFF;
                let total = (w as usize) * (h as usize);
                if total > 0 {
                    self.vram_write = Some(VramWrite {
                        x: x & 0x3FF,
                        y: y & 0x1FF,
                        total,
                        written: 0,
                        has_half: false,
                    });
                }
            }
            0xC0..=0xDF => {
                let x = words[1] & 0xFFFF;
                let y = (words[1] >> 16) & 0xFFFF;
                let w = (words[2] & 0xFFFF) as usize;
                let h = ((words[2] >> 16) & 0xFFFF) as usize;
                let mut data = Vec::with_capacity((w * h + 1) & !1);
                for row in 0..h {
                    for col in 0..w {
                        let px = (x as usize + col) & 0x3FF;
                        let py = (y as usize + row) & 0x1FF;
                        data.push(self.vram[py * VRAM_WIDTH + px]);
                    }
                }
                if data.len() % 2 == 1 {
                    data.push(0);
                }
                self.vram_read = Some(VramRead { data, pos: 0 });
            }
            _ => {}
        }
    }

    fn exec_fill(&mut self, words: &[u32]) {
        let color = words[0] & 0xFFFFFF;
        let r = (color & 0xFF) as u16 >> 3;
        let g = ((color >> 8) & 0xFF) as u16 >> 3;
        let b = ((color >> 16) & 0xFF) as u16 >> 3;
        let fill = (b << 10) | (g << 5) | r;
        let x = (words[1] & 0x3FF) & !0xF;
        let y = (words[1] >> 16) & 0x1FF;
        let w = (((words[2] & 0x3FF) + 0xF) & !0xF).min(1024);
        let h = ((words[2] >> 16) & 0x1FF).min(512);
        if w == 0 || h == 0 {
            return;
        }
        for row in 0..h {
            let py = ((y + row) & 0x1FF) as usize;
            let base = py * VRAM_WIDTH;
            for col in 0..w {
                let px = ((x + col) & 0x3FF) as usize;
                self.vram[base + px] = fill;
            }
        }
    }

    fn exec_vram_copy(&mut self, words: &[u32]) {
        let sx = words[1] & 0x3FF;
        let sy = (words[1] >> 16) & 0x1FF;
        let dx = words[2] & 0x3FF;
        let dy = (words[2] >> 16) & 0x1FF;
        let w = (words[3] & 0x3FF).max(1);
        let h = ((words[3] >> 16) & 0x1FF).max(1);
        let mut tmp = Vec::with_capacity((w * h) as usize);
        for row in 0..h {
            for col in 0..w {
                let px = ((sx + col) & 0x3FF) as usize;
                let py = ((sy + row) & 0x1FF) as usize;
                tmp.push(self.vram[py * VRAM_WIDTH + px]);
            }
        }
        for row in 0..h {
            for col in 0..w {
                let px = ((dx + col) & 0x3FF) as usize;
                let py = ((dy + row) & 0x1FF) as usize;
                let idx = py * VRAM_WIDTH + px;
                let val = tmp[(row * w + col) as usize];
                if self.mask_check && (self.vram[idx] & 0x8000) != 0 {
                    continue;
                }
                self.vram[idx] = if self.mask_set { val | 0x8000 } else { val };
            }
        }
    }

    // ------------------------------------------------------------------
    // 多边形 / 直线 / 矩形
    // ------------------------------------------------------------------

    fn parse_uv_word(&self, w: u32) -> (i32, i32) {
        ((w & 0xFF) as i32, ((w >> 8) & 0xFF) as i32)
    }

    fn exec_polygon(&mut self, words: &[u32]) {
        let op = (words[0] >> 24) & 0xFF;
        let raw = (op & 0x01) != 0;
        let semi = (op & 0x02) != 0;
        let tex = (op & 0x04) != 0;
        let quad = (op & 0x08) != 0;
        let gouraud = (op & 0x10) != 0;
        let verts = if quad { 4 } else { 3 };
        let mut idx = 1usize;
        let mut colors = [(0i32, 0i32, 0i32); 4];
        colors[0] = (
            (words[0] & 0xFF) as i32,
            ((words[0] >> 8) & 0xFF) as i32,
            ((words[0] >> 16) & 0xFF) as i32,
        );
        let mut vs = [Vertex { x: 0, y: 0, r: 0, g: 0, b: 0, u: 0, v: 0 }; 4];
        let mut clut = 0u32;
        let mut tpage = 0u32;
        for i in 0..verts {
            if gouraud && i > 0 {
                let c = words[idx];
                idx += 1;
                colors[i] = (
                    (c & 0xFF) as i32,
                    ((c >> 8) & 0xFF) as i32,
                    ((c >> 16) & 0xFF) as i32,
                );
            }
            let xy = words[idx];
            idx += 1;
            let mut x = sign11(xy & 0x7FF);
            let mut y = sign11((xy >> 16) & 0x7FF);
            if !gouraud {
                colors[i] = colors[0];
            }
            let (mut u, mut v) = (0, 0);
            if tex {
                let uvw = words[idx];
                idx += 1;
                let (uu, vv) = self.parse_uv_word(uvw);
                u = uu;
                v = vv;
                if i == 0 {
                    clut = uvw >> 16;
                } else if i == 1 {
                    tpage = uvw >> 16;
                }
            }
            x += self.offset_x;
            y += self.offset_y;
            vs[i] = Vertex {
                x,
                y,
                r: colors[i].0,
                g: colors[i].1,
                b: colors[i].2,
                u,
                v,
            };
        }
        let ctx = DrawCtx { tex, raw, semi, tpage, clut };
        if quad {
            self.draw_triangle(&[vs[0], vs[1], vs[2]], &ctx);
            self.draw_triangle(&[vs[1], vs[2], vs[3]], &ctx);
        } else {
            self.draw_triangle(&[vs[0], vs[1], vs[2]], &ctx);
        }
    }

    fn exec_line(&mut self, cmd: u32, words: &[u32]) {
        let op = (cmd >> 24) & 0xFF;
        let semi = (op & 0x02) != 0;
        let polyline = (op & 0x08) != 0;
        let gouraud = (op & 0x10) != 0;
        let mut idx = 1usize;
        let mut c = [
            (cmd & 0xFF) as i32,
            ((cmd >> 8) & 0xFF) as i32,
            ((cmd >> 16) & 0xFF) as i32,
        ];
        let mut prev: Option<Vertex> = None;
        let count = if polyline { words.len() / if gouraud { 2 } else { 1 } } else { 2 };
        for i in 0..count {
            if gouraud && i > 0 {
                let col = words.get(idx).copied().unwrap_or(0);
                idx += 1;
                c = [
                    (col & 0xFF) as i32,
                    ((col >> 8) & 0xFF) as i32,
                    ((col >> 16) & 0xFF) as i32,
                ];
            }
            let xy = words.get(idx).copied().unwrap_or(0);
            idx += 1;
            let x = sign11(xy & 0x7FF) + self.offset_x;
            let y = sign11((xy >> 16) & 0x7FF) + self.offset_y;
            let v = Vertex { x, y, r: c[0], g: c[1], b: c[2], u: 0, v: 0 };
            if let Some(p) = prev {
                let ctx = DrawCtx { tex: false, raw: false, semi, tpage: 0, clut: 0 };
                self.draw_line(p, v, &ctx);
            }
            prev = Some(v);
        }
    }

    fn exec_rect(&mut self, words: &[u32]) {
        let op = (words[0] >> 24) & 0xFF;
        let raw = (op & 0x01) != 0;
        let semi = (op & 0x02) != 0;
        let tex = (op & 0x04) != 0;
        let siz = (op >> 3) & 3;
        let color = words[0];
        let mut cr = (color & 0xFF) as i32;
        let mut cg = ((color >> 8) & 0xFF) as i32;
        let mut cb = ((color >> 16) & 0xFF) as i32;
        let x0 = sign11(words[1] & 0x7FF) + self.offset_x;
        let y0 = sign11((words[1] >> 16) & 0x7FF) + self.offset_y;
        let mut idx = 2usize;
        let (mut u0, mut v0, mut clut) = (0i32, 0i32, 0u32);
        if tex {
            let uvw = words[idx];
            idx += 1;
            let (uu, vv) = self.parse_uv_word(uvw);
            u0 = uu;
            v0 = vv;
            clut = uvw >> 16;
        }
        let (w, h) = match siz {
            0 => {
                let wh = words.get(idx).copied().unwrap_or(0);
                ((wh & 0x3FF) as i32, ((wh >> 16) & 0x1FF) as i32)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        if w == 0 || h == 0 {
            return;
        }
        let tpage = self.tex_page;
        let flip_x = (tpage & (1 << 12)) != 0;
        let flip_y = (tpage & (1 << 13)) != 0;
        for dy in 0..h {
            for dx in 0..w {
                let u = if flip_x { u0 - dx } else { u0 + dx };
                let v = if flip_y { v0 - dy } else { v0 + dy };
                let ctx = DrawCtx { tex, raw, semi, tpage, clut };
                self.shade_pixel(x0 + dx, y0 + dy, cr, cg, cb, u, v, &ctx);
            }
        }
        let _ = (&mut cr, &mut cg, &mut cb);
    }

    // ------------------------------------------------------------------
    // 光栅化
    // ------------------------------------------------------------------

    fn draw_triangle(&mut self, v: &[Vertex; 3], ctx: &DrawCtx) {
        let a = v[0];
        let mut b = v[1];
        let mut c = v[2];
        let mut area = ((b.x - a.x) as i64) * ((c.y - a.y) as i64)
            - ((c.x - a.x) as i64) * ((b.y - a.y) as i64);
        if area == 0 {
            return;
        }
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
            area = -area;
        }
        let min_x = a.x.min(b.x).min(c.x).max(self.draw_left).max(0);
        let max_x = a.x.max(b.x).max(c.x).min(self.draw_right).min(VRAM_WIDTH as i32 - 1);
        let min_y = a.y.min(b.y).min(c.y).max(self.draw_top).max(0);
        let max_y = a.y.max(b.y).max(c.y).min(self.draw_bottom).min(VRAM_HEIGHT as i32 - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }
        let inv_area = 1.0f32 / area as f32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let e0 = ((c.x - b.x) as i64) * ((y - b.y) as i64)
                    - ((c.y - b.y) as i64) * ((x - b.x) as i64);
                let e1 = ((a.x - c.x) as i64) * ((y - c.y) as i64)
                    - ((a.y - c.y) as i64) * ((x - c.x) as i64);
                let e2 = ((b.x - a.x) as i64) * ((y - a.y) as i64)
                    - ((b.y - a.y) as i64) * ((x - a.x) as i64);
                if e0 < 0 || e1 < 0 || e2 < 0 {
                    continue;
                }
                let w0 = e0 as f32 * inv_area;
                let w1 = e1 as f32 * inv_area;
                let w2 = e2 as f32 * inv_area;
                let r = (a.r as f32 * w0 + b.r as f32 * w1 + c.r as f32 * w2) as i32;
                let g = (a.g as f32 * w0 + b.g as f32 * w1 + c.g as f32 * w2) as i32;
                let bl = (a.b as f32 * w0 + b.b as f32 * w1 + c.b as f32 * w2) as i32;
                let u = (a.u as f32 * w0 + b.u as f32 * w1 + c.u as f32 * w2) as i32;
                let vv = (a.v as f32 * w0 + b.v as f32 * w1 + c.v as f32 * w2) as i32;
                self.shade_pixel(x, y, r, g, bl, u, vv, ctx);
            }
        }
    }

    fn draw_line(&mut self, a: Vertex, b: Vertex, ctx: &DrawCtx) {
        let dx = (b.x - a.x).abs();
        let dy = (b.y - a.y).abs();
        let steps = dx.max(dy);
        if steps == 0 {
            self.shade_pixel(a.x, a.y, a.r, a.g, a.b, 0, 0, ctx);
            return;
        }
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = (a.x as f32 + (b.x - a.x) as f32 * t).round() as i32;
            let y = (a.y as f32 + (b.y - a.y) as f32 * t).round() as i32;
            let r = (a.r as f32 + (b.r - a.r) as f32 * t) as i32;
            let g = (a.g as f32 + (b.g - a.g) as f32 * t) as i32;
            let bl = (a.b as f32 + (b.b - a.b) as f32 * t) as i32;
            self.shade_pixel(x, y, r, g, bl, 0, 0, ctx);
        }
    }

    fn shade_pixel(
        &mut self,
        x: i32,
        y: i32,
        r: i32,
        g: i32,
        b: i32,
        u: i32,
        v: i32,
        ctx: &DrawCtx,
    ) {
        if x < self.draw_left || x > self.draw_right || y < self.draw_top || y > self.draw_bottom {
            return;
        }
        if x < 0 || x >= VRAM_WIDTH as i32 || y < 0 || y >= VRAM_HEIGHT as i32 {
            return;
        }
        let mut cr = r.clamp(0, 255) as i32;
        let mut cg = g.clamp(0, 255) as i32;
        let mut cb = b.clamp(0, 255) as i32;
        let mut semi = ctx.semi;
        if ctx.tex {
            let (tr, tg, tb, tflag) = self.sample_texture(u, v, ctx.tpage, ctx.clut);
            if ctx.raw {
                cr = tr as i32;
                cg = tg as i32;
                cb = tb as i32;
            } else {
                cr = ((cr * tr as i32) >> 7).min(255);
                cg = ((cg * tg as i32) >> 7).min(255);
                cb = ((cb * tb as i32) >> 7).min(255);
            }
            semi = ctx.semi && tflag;
        }
        let mut color15 = ((cb as u16 >> 3) << 10) | ((cg as u16 >> 3) << 5) | (cr as u16 >> 3);
        let idx = y as usize * VRAM_WIDTH + x as usize;
        let bg = self.vram[idx];
        if self.mask_check && (bg & 0x8000) != 0 {
            return;
        }
        if semi {
            let abr = (ctx.tpage >> 5) & 3;
            color15 = blend15(bg, color15, abr);
        }
        if self.mask_set {
            color15 |= 0x8000;
        }
        self.vram[idx] = color15;
    }

    fn sample_texture(&self, u: i32, v: i32, tpage: u32, clut: u32) -> (u8, u8, u8, bool) {
        // 纹理窗口
        let tw = self.tex_window;
        let mask_x = ((tw & 0x1F) * 8) as i32;
        let mask_y = (((tw >> 5) & 0x1F) * 8) as i32;
        let off_x = (((tw >> 10) & 0x1F) * 8) as i32;
        let off_y = (((tw >> 15) & 0x1F) * 8) as i32;
        let mut uu = u & 0xFF;
        let mut vv = v & 0xFF;
        uu = (uu & !mask_x) | (off_x & mask_x);
        vv = (vv & !mask_y) | (off_y & mask_y);

        let tx = (tpage & 0xF) as usize * 64;
        let ty = if (tpage & 0x10) != 0 { 256 } else { 0 };
        let tpf = (tpage >> 7) & 3;
        let vx = (tx + uu as usize) & 0x3FF;
        let vy = (ty + vv as usize) & 0x1FF;
        let texel: u16 = match tpf {
            0 => {
                let word = self.vram[vy * VRAM_WIDTH + (vx >> 2)];
                let index = (word >> ((vx & 3) * 4)) & 0xF;
                let cx = (clut & 0x3F) as usize * 16;
                let cy = ((clut >> 6) & 0x1FF) as usize;
                self.vram[(cy & 0x1FF) * VRAM_WIDTH + ((cx + index as usize) & 0x3FF)]
            }
            1 => {
                let word = self.vram[vy * VRAM_WIDTH + (vx >> 1)];
                let index = (word >> ((vx & 1) * 8)) & 0xFF;
                let cx = (clut & 0x3F) as usize * 16;
                let cy = ((clut >> 6) & 0x1FF) as usize;
                self.vram[(cy & 0x1FF) * VRAM_WIDTH + ((cx + index as usize) & 0x3FF)]
            }
            _ => self.vram[vy * VRAM_WIDTH + vx],
        };
        let r = ((texel & 0x1F) << 3 | (texel & 0x1F) >> 2) as u8;
        let g = (((texel >> 5) & 0x1F) << 3 | ((texel >> 5) & 0x1F) >> 2) as u8;
        let b = (((texel >> 10) & 0x1F) << 3 | ((texel >> 10) & 0x1F) >> 2) as u8;
        (r, g, b, (texel & 0x8000) != 0)
    }

    // ------------------------------------------------------------------
    // 显示输出
    // ------------------------------------------------------------------

    /// 把 VRAM 中显示区域渲染为 320×240 RGBA8888（数值 0xAABBGGRR）。
    pub fn render(&self, out: &mut [u32]) {
        debug_assert_eq!(out.len(), SCREEN_W * SCREEN_H);
        if !self.display_enabled {
            for p in out.iter_mut() {
                *p = 0xFF00_0000;
            }
            return;
        }
        let sx = self.display_start_x as usize;
        let sy = self.display_start_y as usize;
        for y in 0..SCREEN_H {
            let vy = (sy + y) & 0x1FF;
            let row = vy * VRAM_WIDTH;
            let dst = y * SCREEN_W;
            for x in 0..SCREEN_W {
                let vx = (sx + x) & 0x3FF;
                let v = self.vram[row + vx];
                let r = ((v & 0x1F) << 3 | (v & 0x1F) >> 2) as u32;
                let g = (((v >> 5) & 0x1F) << 3 | ((v >> 5) & 0x1F) >> 2) as u32;
                let b = (((v >> 10) & 0x1F) << 3 | ((v >> 10) & 0x1F) >> 2) as u32;
                out[dst + x] = 0xFF00_0000 | (b << 16) | (g << 8) | r;
            }
        }
    }
    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save(&self, w: &mut corememo_core::StateWriter) {
        let mut vb = Vec::with_capacity(self.vram.len() * 2);
        for p in &self.vram {
            vb.extend_from_slice(&p.to_le_bytes());
        }
        w.bytes(&vb);
        w.u32(self.pending.len() as u32);
        for p in &self.pending {
            w.u32(*p);
        }
        w.u32(self.need as u32);
        w.bool(self.polyline);
        match &self.vram_write {
            Some(v) => {
                w.bool(true);
                w.u32(v.x);
                w.u32(v.y);
                w.u32(v.total as u32);
                w.u32(v.written as u32);
                w.bool(v.has_half);
            }
            None => w.bool(false),
        }
        match &self.vram_read {
            Some(v) => {
                w.bool(true);
                w.u32(v.data.len() as u32);
                for d in &v.data {
                    w.u16(*d);
                }
                w.u32(v.pos as u32);
            }
            None => w.bool(false),
        }
        w.u32(self.tex_page);
        w.u32(self.tex_window);
        w.u32(self.draw_left as u32);
        w.u32(self.draw_top as u32);
        w.u32(self.draw_right as u32);
        w.u32(self.draw_bottom as u32);
        w.u32(self.offset_x as u32);
        w.u32(self.offset_y as u32);
        w.bool(self.mask_set);
        w.bool(self.mask_check);
        w.bool(self.display_enabled);
        w.u32(self.display_start_x);
        w.u32(self.display_start_y);
        w.u32(self.display_h.0);
        w.u32(self.display_h.1);
        w.u32(self.display_v.0);
        w.u32(self.display_v.1);
        w.u32(self.display_mode);
        w.u32(self.dma_direction);
        w.u32(self.read_reg);
        w.bool(self.irq);
    }

    pub fn load(&mut self, r: &mut corememo_core::StateReader) -> Result<(), corememo_core::CoreError> {
        let n = self.vram.len() * 2;
        let vb = r.bytes(n)?;
        for (i, p) in self.vram.iter_mut().enumerate() {
            *p = u16::from_le_bytes([vb[i * 2], vb[i * 2 + 1]]);
        }
        let count = r.u32()? as usize;
        self.pending.clear();
        for _ in 0..count {
            self.pending.push(r.u32()?);
        }
        self.need = r.u32()? as usize;
        self.polyline = r.bool()?;
        if r.bool()? {
            self.vram_write = Some(VramWrite {
                x: r.u32()?,
                y: r.u32()?,
                total: r.u32()? as usize,
                written: r.u32()? as usize,
                has_half: r.bool()?,
            });
        } else {
            self.vram_write = None;
        }
        if r.bool()? {
            let count = r.u32()? as usize;
            let mut data = Vec::with_capacity(count);
            for _ in 0..count {
                data.push(r.u16()?);
            }
            self.vram_read = Some(VramRead { data, pos: r.u32()? as usize });
        } else {
            self.vram_read = None;
        }
        self.tex_page = r.u32()?;
        self.tex_window = r.u32()?;
        self.draw_left = r.u32()? as i32;
        self.draw_top = r.u32()? as i32;
        self.draw_right = r.u32()? as i32;
        self.draw_bottom = r.u32()? as i32;
        self.offset_x = r.u32()? as i32;
        self.offset_y = r.u32()? as i32;
        self.mask_set = r.bool()?;
        self.mask_check = r.bool()?;
        self.display_enabled = r.bool()?;
        self.display_start_x = r.u32()?;
        self.display_start_y = r.u32()?;
        self.display_h = (r.u32()?, r.u32()?);
        self.display_v = (r.u32()?, r.u32()?);
        self.display_mode = r.u32()?;
        self.dma_direction = r.u32()?;
        self.read_reg = r.u32()?;
        self.irq = r.bool()?;
        Ok(())
    }
}

#[inline]
fn sign11(v: u32) -> i32 {
    let v = (v & 0x7FF) as i32;
    if v & 0x400 != 0 {
        v - 0x800
    } else {
        v
    }
}

fn blend15(bg: u16, fg: u16, mode: u32) -> u16 {
    let br = (bg & 0x1F) as i32;
    let bgc = ((bg >> 5) & 0x1F) as i32;
    let bb = ((bg >> 10) & 0x1F) as i32;
    let fr = (fg & 0x1F) as i32;
    let fgc = ((fg >> 5) & 0x1F) as i32;
    let fb = ((fg >> 10) & 0x1F) as i32;
    let mix = |b: i32, f: i32| -> u16 {
        let v = match mode {
            0 => (b + f) / 2,
            1 => b + f,
            2 => b - f,
            _ => b + f / 4,
        };
        v.clamp(0, 31) as u16
    };
    mix(br, fr) | (mix(bgc, fgc) << 5) | (mix(bb, fb) << 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gp0(g: &mut Gpu, words: &[u32]) {
        for &w in words {
            g.write_gp0(w);
        }
    }

    fn px(g: &Gpu, x: usize, y: usize) -> u16 {
        g.vram[y * VRAM_WIDTH + x]
    }

    #[test]
    fn fill_rect_writes_vram() {
        let mut g = Gpu::new();
        gp0(&mut g, &[0x0200_00FF, 0x0000_0000, 0x0010_0010]);
        assert_eq!(px(&g, 0, 0) & 0x7FFF, 0x001F);
        assert_eq!(px(&g, 15, 15) & 0x7FFF, 0x001F);
        assert_eq!(px(&g, 16, 0), 0);
    }

    #[test]
    fn flat_triangle_draws_inside_only() {
        let mut g = Gpu::new();
        gp0(&mut g, &[0xE300_0000, 0xE400_0000 | (0x1FF << 10) | 0x3FF]);
        // 三角形 (10,10) (50,10) (10,50)，纯红
        gp0(&mut g, &[0x2000_00FF, 0x000A_000A, 0x000A_0032, 0x0032_000A]);
        assert_eq!(px(&g, 12, 12) & 0x7FFF, 0x001F);
        assert_eq!(px(&g, 45, 45), 0); // 斜边外
    }

    #[test]
    fn vram_write_and_read_roundtrip() {
        let mut g = Gpu::new();
        // CPU → VRAM: 目标 (0,0)，2x1 半字
        gp0(&mut g, &[0xA000_0000, 0x0000_0000, 0x0001_0002, 0x1234_5678]);
        assert_eq!(px(&g, 0, 0), 0x5678);
        assert_eq!(px(&g, 1, 0), 0x1234);
        // VRAM → CPU
        gp0(&mut g, &[0xC000_0000, 0x0000_0000, 0x0001_0002]);
        assert_eq!(g.read_gp0(), 0x1234_5678);
        assert_eq!(g.read_status() & (1 << 27), 0);
    }

    #[test]
    fn rect_uses_texpage_and_clut() {
        let mut g = Gpu::new();
        // CLUT 放在 (0, 500)：索引 1 = 绿色
        g.vram[500 * VRAM_WIDTH + 1] = 0x03E0;
        // 4bpp 纹理页 x=0,y=256；像素 (0,0) 的索引 1
        let tex_idx = 256 * VRAM_WIDTH;
        g.vram[tex_idx] = 0x0001;
        // E1: texpage: tbx=0, tby=1 (y=256), tpf=0
        gp0(&mut g, &[0xE100_0010]);
        // 原始纹理矩形 8x8（raw=1 直接输出纹理色）：顶点 (0,0)，uv=(0,0)
        let clut = (500u32 << 6) & 0xFFFF;
        gp0(&mut g, &[0x6500_0000, 0x0000_0000, clut << 16, 0x0008_0008]);
        let c = px(&g, 0, 0);
        assert_eq!(c & 0x7FFF, 0x03E0);
    }

    #[test]
    fn render_maps_display_start() {
        let mut g = Gpu::new();
        g.display_enabled = true;
        g.vram[0] = 0x001F; // 红
        let mut out = vec![0u32; SCREEN_W * SCREEN_H];
        g.render(&mut out);
        assert_eq!(out[0] & 0xFFFFFF, 0x0000FF);
    }
}
