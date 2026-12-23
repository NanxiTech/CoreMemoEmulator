//! CPS-1 视频渲染（恐龙快打配置）。
//!
//! 分辨率 384×224，3 层卷轴 + 精灵 + 4bpp 平面 tile。参照 MAME `cps1_v.cpp`：
//! * gfx region 为 4MB，tile 布局 8×8/16×16/32×32，4 位平面偏移 `{24,16,8,0}`；
//! * CD63B PAL 把 tile code 0x0000-0x7fff 映射到两个 0x8000 bank；
//! * 调色板 12bit RGB + 4bit 亮度，6 页各 0x200 项；
//! * 三卷轴层 8/16/32px，按 CPS-B layer control 决定的顺序与精灵合成。

use crate::bus::{Cps1Bus, A_OBJ_BASE, A_PALETTE_BASE, A_SCROLL1_BASE, A_SCROLL2_BASE, A_SCROLL3_BASE, A_SCROLL1_X, A_SCROLL1_Y, A_SCROLL2_X, A_SCROLL2_Y, A_SCROLL3_X, A_SCROLL3_Y, A_VIDEOCONTROL, B_LAYER_CONTROL};
use crate::rom::Cps1Roms;

pub const SCREEN_W: usize = 384;
pub const SCREEN_H: usize = 224;

/// CPS-1 原始扫描坐标的可见区域起点（MAME：HBEND=64, VBEND=16）。
/// 384×224 的 framebuffer 对应硬件坐标 x=64..447、y=16..239。
const VISIBLE_X0: i32 = 64;
const VISIBLE_Y0: i32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GfxType { Sprites, Scroll1, Scroll2, Scroll3 }

/// CD63B PAL：两个 0x8000 bank，bank_sizes = {0x8000, 0x8000}。
/// `gfxrom_bank_mapper()` 会先按层左移（scroll1=0, scroll2/sprites=1, scroll3=3），
/// 落在 `0..=0xffff` 的 code 经 bank 映射后右移回来，等价于按层上限截断。
fn gfx_mapper(ty: GfxType, code: u16) -> Option<usize> {
    let max = match ty {
        GfxType::Scroll3 => 0x1fff,
        _ => 0x7fff,
    };
    let c = code as usize;
    if c <= max { Some(c) } else { None }
}

fn base_addr(reg: u16, align: usize) -> usize {
    ((reg as usize) * 0x100) & 0x3_ffff & !(align - 1)
}

/// 取 4bpp 平面 tile 中一个像素的颜色索引。
///
/// MAME `cps1_layout8x8` 里的 stride / plane / x / y 都是**位偏移**：
/// * stride = 64*8 bit = 64 byte / tile；
/// * plane offsets = {24,16,8,0} bit = {3,2,1,0} byte；
/// * x = 0..7 bit（同一字节内的 bit 0..7）；
/// * y = 0..7 行，每行 64 bit = 8 byte。
///
/// `x_byte_offset` 用于 8x8_2 / 16x16 / 32x32 的右半子块：x 偏移 32 bit = 4 byte。
fn tile_pixel(gfx: &[u8], code: usize, x: usize, y: usize, x_byte_offset: usize) -> usize {
    let base = code * 64;
    let off = base + y * 8 + x_byte_offset;
    if off + 3 >= gfx.len() {
        return 0x0f; // 越界按 MAME 的空 tile 处理（全 pen15 透明）
    }
    let mut pen = 0usize;
    for (bit, plane) in [3usize, 2, 1, 0].iter().enumerate() {
        // CPS-1 图形数据每字节高位在左：x=0 对应 bit7。
        if gfx[off + *plane] & (1 << (7 - x)) != 0 {
            pen |= 1 << (3 - bit);
        }
    }
    pen
}

/// 构建 6 页 × 512 色的调色板，返回 RGBA8888（小端 u32 = 0xAABBGGRR）。
fn build_palette(bus: &Cps1Bus) -> Vec<u32> {
    let base = base_addr(bus.cps_a[A_PALETTE_BASE], 0x400);
    let mut palette = vec![0u32; 0xc00];
    for (i, pen) in palette.iter_mut().enumerate() {
        if base + i * 2 + 1 >= bus.gfxram.len() {
            break;
        }
        let hi = bus.gfxram[base + i * 2] as u16;
        let lo = bus.gfxram[base + i * 2 + 1] as u16;
        let raw = (hi << 8) | lo;
        let bright = 0x0f + ((raw >> 12) as i32) * 2;
        let cvt = |shift: i32| -> u8 {
            let c = ((raw >> shift) & 0x0f) as i32 * 0x11 * bright / 0x2d;
            c.clamp(0, 255) as u8
        };
        let r = cvt(8);
        let g = cvt(4);
        let b = cvt(0);
        *pen = (0xffu32 << 24) | ((b as u32) << 16) | ((g as u32) << 8) | r as u32;
    }
    palette
}

/// 写入一个像素（不透明覆盖，颜色来自调色板；pen==0 透明）。
fn put(buf: &mut [u32], x: i32, y: i32, color: u32) {
    if x >= 0 && x < SCREEN_W as i32 && y >= 0 && y < SCREEN_H as i32 {
        buf[y as usize * SCREEN_W + x as usize] = color;
    }
}

/// 渲染一个卷轴层。tile_size 为 8/16/32。
fn render_scroll(
    bus: &Cps1Bus, gfx: &[u8], palette: &[u32], buf: &mut [u32],
    layer: usize, tile_size: usize, scrollx: i16, scrolly: i16,
) {
    let base_reg = match layer {
        0 => bus.cps_a[A_SCROLL1_BASE],
        1 => bus.cps_a[A_SCROLL2_BASE],
        _ => bus.cps_a[A_SCROLL3_BASE],
    };
    let ram_base = base_addr(base_reg, 0x4000);
    if ram_base + 0x4000 > bus.gfxram.len() {
        return;
    }
    let ty = match layer { 0 => GfxType::Scroll1, 1 => GfxType::Scroll2, _ => GfxType::Scroll3 };
    let pal_offset = match layer { 0 => 0x20, 1 => 0x40, _ => 0x60 };

    // 每个 tile 在 VRAM 中 2 字节：code(word) + attr(word)，共 64×64。
    // tile 索引内存布局：tilemapN_scan → (row & mask) + ((col & 0x3f) << shift) + ((row & high) << 6)
    let row_bits = match tile_size { 8 => 5, 16 => 4, _ => 3 };
    let row_high = 64 - (1 << row_bits);
    for py in (0..SCREEN_H).step_by(tile_size) {
        for px in (0..SCREEN_W).step_by(tile_size) {
            // MAME tilemap 内部 effective_rowscroll = -register，
            // 所以 dest = world - register，反解 world = dest + register。
            // dest 是 CPS-1 原始扫描坐标，需要加上可见区起点。
            let world_x = px as i32 + VISIBLE_X0 + scrollx as i32;
            let world_y = py as i32 + VISIBLE_Y0 + scrolly as i32;
            let col = (world_x.div_euclid(tile_size as i32) & 0x3f) as usize;
            let row = (world_y.div_euclid(tile_size as i32) & 0x3f) as usize;
            let scan = (row & ((1 << row_bits) - 1))
                + ((col & 0x3f) << row_bits)
                + ((row & row_high) << 6);
            let ram_off = ram_base + scan * 4;
            if ram_off + 4 > bus.gfxram.len() {
                continue;
            }
            let code = ((bus.gfxram[ram_off] as u16) << 8) | bus.gfxram[ram_off + 1] as u16;
            let attr = ((bus.gfxram[ram_off + 2] as u16) << 8) | bus.gfxram[ram_off + 3] as u16;
            let Some(code) = gfx_mapper(ty, code) else { continue };
            let flipx = attr & 0x20 != 0;
            let flipy = attr & 0x40 != 0;
            let pal = (pal_offset + (attr & 0x1f) as usize) * 16;
            for sy in 0..tile_size {
                for sx in 0..tile_size {
                    let (tx, ty_) = if flipx { (tile_size - 1 - sx, sy) } else { (sx, sy) };
                    let (tx, ty_) = if flipy { (tx, tile_size - 1 - ty_) } else { (tx, ty_) };
                    // 按 MAME gfx_layout 还原 8x8 子块：
                    // * 8x8：scroll1 用 tile_index bit5 在左右两个 8x8 bank 间切换；
                    // * 16x16：2x2 子块，行方向每 8 行占 2 个 8x8 tile；
                    // * 32x32：4x4 子块，每 8 行占 2 个 8x8 tile，列方向每 16px 进 1 个 tile。
                    let (tile_code, x_byte_offset) = match tile_size {
                        8 => {
                            let gfxset = (scan >> 5) & 1;
                            (code, gfxset * 4)
                        }
                        16 => {
                            let bx = tx / 8;
                            let by = ty_ / 8;
                            (code * 2 + by, bx * 4)
                        }
                        _ => {
                            let bx = tx / 8;
                            let by = ty_ / 8;
                            (code * 8 + 2 * by + bx / 2, (bx % 2) * 4)
                        }
                    };
                    let pen = tile_pixel(gfx, tile_code, tx % 8, ty_ % 8, x_byte_offset);
                    if pen == 0x0f {
                        continue; // CPS-1 卷轴层 pen15 为透明色
                    }
                    if pal + pen < palette.len() {
                        // 负向滚动时 world 坐标的子 tile 偏移可能大于屏幕坐标，
                        // 必须用有符号运算，否则 usize 会下溢。
                        let dx = px as i32 + sx as i32
                            - world_x.rem_euclid(tile_size as i32);
                        let dy = py as i32 + sy as i32
                            - world_y.rem_euclid(tile_size as i32);
                        put(buf, dx, dy, palette[pal + pen]);
                    }
                }
            }
        }
    }
}

/// 绘制一个 16×16 精灵块（由 2×2 个 8×8 tile 组成）。
#[allow(clippy::too_many_arguments)]
fn draw_sprite16(
    gfx: &[u8], palette: &[u32], buf: &mut [u32],
    mapped: usize, col: usize, flipx: bool, flipy: bool, sx: i32, sy: i32,
) {
    let pal = col * 16;
    for ty in 0..16 {
        for tx in 0..16 {
            let (utx, uty) = if flipx { (15 - tx, ty) } else { (tx, ty) };
            let (utx, uty) = if flipy { (utx, 15 - uty) } else { (utx, uty) };
            let bx = utx / 8;
            let by = uty / 8;
            let tile_code = mapped * 2 + by;
            let pen = tile_pixel(gfx, tile_code, utx % 8, uty % 8, bx * 4);
            if pen == 0x0f {
                continue; // MAME prio_transpen(..., 15)
            }
            if pal + pen < palette.len() {
                put(buf, sx + tx as i32, sy + ty as i32, palette[pal + pen]);
            }
        }
    }
}

/// 渲染精灵层（每项 8 字节：x, y, code, attr）。
///
/// 参照 MAME `cps1_render_sprites()`：
/// * `attr & 0xff00 == 0xff00` 是精灵表结束标记；
/// * `attr & 0xff00 != 0` 表示分块精灵，`nx = ((attr & 0x0f00) >> 8) + 1`、
///   `ny = ((attr & 0xf000) >> 12) + 1`，由 nx×ny 个 16×16 块拼成；
/// * 否则是普通单个 16×16 精灵。
fn render_sprites(bus: &Cps1Bus, gfx: &[u8], palette: &[u32], buf: &mut [u32]) {
    let obj_base = base_addr(bus.cps_a[A_OBJ_BASE], 0x800);
    if obj_base + 0x800 > bus.gfxram.len() {
        return;
    }
    let entries = 0x800 / 8;
    let mut count = entries;
    for i in 0..entries {
        let off = obj_base + i * 8;
        let color = ((bus.gfxram[off + 6] as u16) << 8) | bus.gfxram[off + 7] as u16;
        if color & 0xff00 == 0xff00 {
            count = i;
            break;
        }
    }
    for i in (0..count).rev() {
        let off = obj_base + i * 8;
        let x = ((bus.gfxram[off] as u16) << 8) | bus.gfxram[off + 1] as u16;
        let y = ((bus.gfxram[off + 2] as u16) << 8) | bus.gfxram[off + 3] as u16;
        let code = ((bus.gfxram[off + 4] as u16) << 8) | bus.gfxram[off + 5] as u16;
        let color = ((bus.gfxram[off + 6] as u16) << 8) | bus.gfxram[off + 7] as u16;
        let Some(mapped) = gfx_mapper(GfxType::Sprites, code) else { continue };
        let col = (color & 0x1f) as usize;
        let flipx = color & 0x20 != 0;
        let flipy = color & 0x40 != 0;
        if color & 0xff00 != 0 {
            let nx = ((color & 0x0f00) >> 8) as usize + 1;
            let ny = ((color & 0xf000) >> 12) as usize + 1;
            for nys in 0..ny {
                for nxs in 0..nx {
                    let sx = ((x as usize + nxs * 16) & 0x1ff) as i32 - VISIBLE_X0;
                    let sy = ((y as usize + nys * 16) & 0x1ff) as i32 - VISIBLE_Y0;
                    let x_idx = if flipx {
                        (mapped + (nx - 1) - nxs) & 0xf
                    } else {
                        (mapped + nxs) & 0xf
                    };
                    let y_idx = if flipy {
                        0x10 * (ny - 1 - nys)
                    } else {
                        0x10 * nys
                    };
                    let sub = (mapped & !0xf) + x_idx + y_idx;
                    draw_sprite16(
                        gfx, palette, buf, sub, col, flipx, flipy, sx, sy,
                    );
                }
            }
        } else {
            draw_sprite16(
                gfx, palette, buf, mapped, col, flipx, flipy,
                (x as usize & 0x1ff) as i32 - VISIBLE_X0,
                (y as usize & 0x1ff) as i32 - VISIBLE_Y0,
            );
        }
    }
}

/// 渲染一帧到 RGBA8888 缓冲。
pub fn render_frame(bus: &Cps1Bus, roms: &Cps1Roms, out: &mut [u32]) {
    let palette = build_palette(bus);
    // MAME screen_update_cps1(): bitmap.fill(0xbff) 作为背景色。
    out.fill(palette[0xbff]);
    let lc = bus.cps_b[B_LAYER_CONTROL];
    // layer control 每 2 位定义一个绘制槽（0=精灵, 1/2/3=卷轴层）。
    let order = [
        ((lc >> 6) & 3) as usize,
        ((lc >> 8) & 3) as usize,
        ((lc >> 10) & 3) as usize,
        ((lc >> 12) & 3) as usize,
    ];
    let sx = [bus.cps_a[A_SCROLL1_X] as i16, bus.cps_a[A_SCROLL2_X] as i16, bus.cps_a[A_SCROLL3_X] as i16];
    let sy = [bus.cps_a[A_SCROLL1_Y] as i16, bus.cps_a[A_SCROLL2_Y] as i16, bus.cps_a[A_SCROLL3_Y] as i16];
    for slot in order {
        match slot {
            0 => render_sprites(bus, &roms.gfx, &palette, out),
            1 => render_scroll(bus, &roms.gfx, &palette, out, 0, 8, sx[0], sy[0]),
            2 => render_scroll(bus, &roms.gfx, &palette, out, 1, 16, sx[1], sy[1]),
            3 => render_scroll(bus, &roms.gfx, &palette, out, 2, 32, sx[2], sy[2]),
            _ => {}
        }
    }
    // CPS-A videocontrol bit15 = 全局 180° 翻转（MAME `flip_screen_set`）。
    // 统一在合成完成后翻转整屏，卷轴层和精灵层都会一起翻转。
    if bus.cps_a[A_VIDEOCONTROL] & 0x8000 != 0 {
        let mut flipped = vec![0u32; out.len()];
        for y in 0..SCREEN_H {
            for x in 0..SCREEN_W {
                flipped[(SCREEN_H - 1 - y) * SCREEN_W + (SCREEN_W - 1 - x)] =
                    out[y * SCREEN_W + x];
            }
        }
        out.copy_from_slice(&flipped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rom::Cps1Roms;

    fn test_roms() -> Cps1Roms {
        Cps1Roms { program: vec![0; 8], gfx: vec![0; 0x40_0000], audio: Vec::new(), qsound_samples: Vec::new() }
    }

    #[test]
    fn tile_pixel_decodes_four_planes() {
        let mut gfx = vec![0u8; 0x40_0000];
        // tile 0: 在 (x=0,y=0) 处四个平面都置位 → pen = 0b1111 = 15
        gfx[0 + 0] = 0b1000_0000; // plane offset 0 (bit3), x=0 对应 bit7
        gfx[0 + 1] = 0b1000_0000; // plane offset 1 (bit2)
        gfx[0 + 2] = 0b1000_0000; // plane offset 2 (bit1)
        gfx[0 + 3] = 0b1000_0000; // plane offset 3 (bit0)
        assert_eq!(tile_pixel(&gfx, 0, 0, 0, 0), 15);
        // (x=1,y=0) 全 0 → pen 0
        assert_eq!(tile_pixel(&gfx, 0, 1, 0, 0), 0);
        // y=1 行偏移 8 字节，也全 0
        assert_eq!(tile_pixel(&gfx, 0, 0, 1, 0), 0);
    }

    #[test]
    fn render_frame_produces_opaque_background() {
        let roms = test_roms();
        let bus = Cps1Bus::new(&roms);
        let mut fb = vec![0u32; SCREEN_W * SCREEN_H];
        render_frame(&bus, &roms, &mut fb);
        assert_eq!(fb.len(), SCREEN_W * SCREEN_H);
        // 背景应是不透明黑（alpha=255）。
        assert!(fb.iter().all(|p| (*p >> 24) == 0xff));
    }
}
