//! 开发辅助：在命令行运行一个 iNES ROM 若干帧并导出最终画面（BMP）。
//!
//! 用法：
//! ```text
//! cargo run -p corememo-fc --example run_rom -- <rom.nes> [--frames N] [--out frame.bmp]
//!     [--input START@30-35,A@60-120,RIGHT@60-150] [--save-check]
//! ```
//!
//! 主要用于适配真实 ROM：观察标题画面、验证 mapper 映射与渲染是否正常。

use corememo_core::button;
use corememo_fc::cart::{Cart, Mirroring};
use corememo_fc::Nes;
use std::io::Write;

fn parse_button(name: &str) -> Option<u32> {
    Some(match name.to_ascii_uppercase().as_str() {
        "A" => button::A,
        "B" => button::B,
        "X" => button::X,
        "Y" => button::Y,
        "SELECT" => button::SELECT,
        "START" => button::START,
        "UP" => button::UP,
        "DOWN" => button::DOWN,
        "LEFT" => button::LEFT,
        "RIGHT" => button::RIGHT,
        "L1" => button::L1,
        "R1" => button::R1,
        _ => return None,
    })
}

fn write_bmp(path: &str, fb: &[u32], width: usize, height: usize) -> std::io::Result<()> {
    let row_size = (width * 3 + 3) & !3;
    let data_size = row_size * height;
    let file_size = 54 + data_size;
    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data_size as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for y in (0..height).rev() {
        for x in 0..width {
            let px = fb[y * width + x];
            out.push((px >> 16) as u8);
            out.push((px >> 8) as u8);
            out.push(px as u8);
        }
        for _ in width * 3..row_size {
            out.push(0);
        }
    }
    let mut f = std::fs::File::create(path)?;
    f.write_all(&out)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("用法: run_rom <rom.nes> [--frames N] [--out frame.bmp] [--input START@30-35] [--save-check]");
        std::process::exit(2);
    }
    let rom_path = args[0].clone();
    let mut frames: u32 = 120;
    let mut out: Option<String> = None;
    let mut inputs: Vec<(u32, u32, u32)> = Vec::new();
    let mut save_check = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--frames" => {
                i += 1;
                frames = args[i].parse().expect("frames");
            }
            "--out" => {
                i += 1;
                out = Some(args[i].clone());
            }
            "--save-check" => save_check = true,
            "--input" => {
                i += 1;
                for part in args[i].split(',') {
                    let (name, range) = part.split_once('@').expect("button@start-end");
                    let (s, e) = range.split_once('-').unwrap_or((range, range));
                    let mask = parse_button(name).expect("button name");
                    inputs.push((s.parse().unwrap(), e.parse().unwrap(), mask));
                }
            }
            other => {
                eprintln!("未知参数: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let data = std::fs::read(&rom_path).expect("读取 ROM 失败");
    let cart = match Cart::from_ines(&data) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("加载失败: {e}");
            std::process::exit(1);
        }
    };
    let prg_kb = cart.prg.len() / 1024;
    let chr_kb = cart.chr.len() / 1024;
    let map_name = match cart.mapper_number {
        0 => "NROM",
        1 => "MMC1",
        2 => "UxROM",
        3 => "CNROM",
        4 => "MMC3",
        5 => "MMC5",
        7 => "AxROM",
        25 => "VRC2/VRC4",
        119 => "TQROM",
        140 => "JF-11/14",
        _ => "?",
    };
    let mir = cart.mirroring();
    let mir = match mir {
        Mirroring::Horizontal => "H",
        Mirroring::Vertical => "V",
        Mirroring::SingleScreen0 => "1S0",
        Mirroring::SingleScreen1 => "1S1",
        Mirroring::FourScreen => "4S",
    };
    println!(
        "ROM: {rom_path}\n  PRG {}KB  CHR {}KB ({})  mapper={} ({map_name})  mirror={mir}  battery={}  chr_ram={}",
        prg_kb,
        chr_kb,
        if cart.chr_is_ram { "RAM" } else { "ROM" },
        cart.mapper_number,
        cart.battery,
        cart.chr_is_ram
    );

    let mut nes = Nes::new(cart);
    let mut sprite_hits = 0u32;
    let mut irq_frames = 0u32;
    let mut total_cycles = 0u64;
    for f in 0..frames {
        let mut mask = 0u32;
        for &(s, e, m) in &inputs {
            if f >= s && f <= e {
                mask |= m;
            }
        }
        let cycles = nes.run_frame(&[mask, 0, 0, 0]);
        total_cycles += cycles as u64;
        let _ = &mut sprite_hits;
        let _ = &mut irq_frames;
    }

    let fb = &nes.fb;
    let non_black = fb
        .iter()
        .filter(|&&p| (p & 0x00FF_FFFF) != 0)
        .count();
    let unique: std::collections::HashSet<u32> = fb.iter().cloned().collect();
    println!(
        "运行 {} 帧，总周期 {}，平均 {:.1} 周期/帧，非黑像素 {}，颜色数 {}",
        frames,
        total_cycles,
        total_cycles as f64 / frames.max(1) as f64,
        non_black,
        unique.len()
    );

    println!(
        "CPU PC=${:04X} A=${:02X} X=${:02X} Y=${:02X} SP=${:02X} | PPU ctrl=${:02X} mask=${:02X} status=${:02X} v=${:04X} t=${:04X} scanline={} | cart_irq={}",
        nes.cpu.pc, nes.cpu.a, nes.cpu.x, nes.cpu.y, nes.cpu.sp,
        nes.ppu.ctrl, nes.ppu.mask, nes.ppu.status, nes.ppu.v, nes.ppu.t, nes.ppu.scanline,
        nes.cart.irq_line()
    );

    if save_check {
        let before = nes.save_state();
        let after_run = {
            let mut buttons = [0u32; 4];
            // 再跑 10 帧让状态发生变化
            for _ in 0..10 {
                nes.run_frame(&mut buttons);
            }
            nes.fb.clone()
        };
        match nes.load_state(&before) {
            Ok(()) => {
                for _ in 0..10 {
                    nes.run_frame(&[0; 4]);
                }
                let same = nes.fb == after_run;
                println!(
                    "存档往返（{} 字节）：重放 10 帧画面{}",
                    before.len(),
                    if same { "一致" } else { "不一致" }
                );
            }
            Err(e) => println!("读档失败: {e}"),
        }
    }

    if let Some(path) = out {
        write_bmp(&path, &nes.fb, 256, 240).expect("写出 BMP 失败");
        println!("已写出画面: {path}");
    }
}
