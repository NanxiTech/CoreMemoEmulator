//! 临时调试：投币 + START 后检查 QSound 是否启用声道并输出非零音频。
use corememo_arcade::ArcadeCore;
use corememo_core::{button, Core};
use std::fs;

fn stats(name: &str, audio: &[i16]) {
    let peak = audio.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0);
    let nz = audio.iter().filter(|s| **s != 0).count();
    let sum: f64 = audio.iter().map(|s| (*s as f64) * (*s as f64)).sum();
    let rms = if audio.is_empty() { 0.0 } else { (sum / audio.len() as f64).sqrt() };
    println!("{name}: samples={} nonzero={} peak={} rms={rms:.1}", audio.len(), nz, peak);
}

fn main() {
    let data = fs::read("Roms/Arcade/dinoxa.zip").unwrap();
    let mut core = ArcadeCore::new();
    core.load_rom(&data).unwrap();
    let mut audio = Vec::new();

    // 1) 开机 / 标题
    for _ in 0..600 {
        core.run_frame(&[0; 4]);
        core.take_audio(&mut audio);
    }
    stats("boot 600f", &audio);
    println!("  qsound={:?} z80={:?}", core.debug_qsound_chip(), core.debug_z80_flags());

    // 2) 投币 + START
    let mut pressed = Vec::new();
    let coin_start = button::L1 | button::START;
    for _ in 0..30 {
        core.run_frame(&[coin_start, 0, 0, 0]);
        core.take_audio(&mut pressed);
    }
    stats("coin+start 30f", &pressed);
    println!("  qsound={:?} z80={:?}", core.debug_qsound_chip(), core.debug_z80_flags());

    // 3) 放开后再跑一段，看是否继续有声
    audio.clear();
    for _ in 0..600 {
        core.run_frame(&[0; 4]);
        core.take_audio(&mut audio);
    }
    stats("after 600f", &audio);
    println!("  qsound={:?} z80={:?}", core.debug_qsound_chip(), core.debug_z80_flags());
    let log = core.debug_qsound_cmd_log();
    let s: Vec<String> = log.iter().rev().take(40).rev().map(|(a, d)| format!("{a:02X}/{d:04X}")).collect();
    println!("  last cmds: {}", s.join(" "));
}
