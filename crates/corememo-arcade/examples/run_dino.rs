//! 恐龙快打冒烟测试：载入 zip，跑 N 帧，输出 BMP 截图与音频统计。
//! 用法：cargo run -p corememo-arcade --example run_dino -- <zip路径> [帧数] [输出bmp] [输出wav]
use corememo_arcade::ArcadeCore;
use corememo_core::Core;
use std::env;
use std::fs;

fn write_wav(path: &str, rate: u32, samples: &[i16]) {
    let data_len = (samples.len() * 2) as u32;
    let mut data = Vec::with_capacity(44 + samples.len() * 2);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + data_len).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes()); // PCM
    data.extend_from_slice(&2u16.to_le_bytes()); // stereo
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 4).to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        data.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, data).unwrap();
}

fn write_bmp(path: &str, w: usize, h: usize, rgba: &[u32]) {
    let mut data = Vec::with_capacity(54 + w * h * 4);
    data.extend_from_slice(b"BM");
    let size = (54 + w * h * 4) as u32;
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(&[0u8; 4]);
    data.extend_from_slice(&54u32.to_le_bytes());
    data.extend_from_slice(&40u32.to_le_bytes());
    data.extend_from_slice(&(w as i32).to_le_bytes());
    data.extend_from_slice(&(h as i32).to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&32u16.to_le_bytes());
    data.extend_from_slice(&[0u8; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            px_to_bgra(rgba[y * w + x], &mut data);
        }
    }
    fs::write(path, data).unwrap();
}

fn px_to_bgra(px: u32, out: &mut Vec<u8>) {
    let r = px & 0xff;
    let g = (px >> 8) & 0xff;
    let b = (px >> 16) & 0xff;
    out.extend_from_slice(&[r as u8, g as u8, b as u8, 0xff]);
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let zip_path = args.get(1).map(String::as_str).unwrap_or("Roms/Arcade/dinoxa.zip");
    let frames: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let out = args.get(3).map(String::as_str).unwrap_or("target/dino.bmp");
    let data = fs::read(zip_path).expect("读取 zip 失败");
    let mut core = ArcadeCore::new();
    core.load_rom(&data).expect("载入 ROM 失败");
    let buttons = [0u32; 4];
    let mut audio: Vec<i16> = Vec::new();
    for _ in 0..frames {
        core.run_frame(&buttons);
        core.take_audio(&mut audio);
    }
    write_bmp(out, core.frame_width(), core.frame_height(), core.framebuffer());
    let wav = args.get(4).map(String::as_str);
    if let Some(w) = wav {
        write_wav(w, core.audio_rate(), &audio);
    }
    let fb = core.framebuffer();
    let nonblack = fb.iter().filter(|p| *p & 0x00ff_ffff != 0).count();
    let colors: std::collections::HashSet<u32> = fb.iter().copied().collect();
    let (pc, regs, sr, cps_a0) = core.debug_cpu_state();
    let peak = audio.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0);
    let nonzero = audio.iter().filter(|s| **s != 0).count();
    let sum_sq: f64 = audio.iter().map(|s| (*s as f64) * (*s as f64)).sum();
    let rms = if audio.is_empty() { 0.0 } else { (sum_sq / audio.len() as f64).sqrt() };
    println!("frames={} fb={}x{} nonblack={} colors={}",
        frames, core.frame_width(), core.frame_height(), nonblack, colors.len());
    println!("PC={pc:06X} SR={sr:04X} A5(FF8000)={:08X} D0={:08X} cps_a0={cps_a0:04X}",
        regs[13], regs[0]);
    println!("audio samples={} ({:.1}s) nonzero={} peak={} rms={:.1}",
        audio.len(), audio.len() as f64 / 2.0 / core.audio_rate() as f64, nonzero, peak, rms);
    println!("saved {out}");
    if let Some(w) = wav {
        println!("saved {w}");
    }
}
