//! 临时调试：单步 68000，记录读取 Q RAM 时的 PC。
use corememo_arcade::ArcadeCore;
use corememo_core::Core;
use std::fs;

fn main() {
    let data = fs::read("Roms/Arcade/dinoxa.zip").unwrap();
    let mut core = ArcadeCore::new();
    core.load_rom(&data).unwrap();
    let b = [0u32; 4];
    // 先跑 10 帧，进入主循环。
    for _ in 0..10 {
        core.run_frame(&b);
    }
    let mut last_len = core.debug_qram_logs().1.len();
    let mut seen = 0usize;
    let mut cycles = 0i32;
    for _ in 0..20_000_000 {
        if cycles >= 200_000 {
            cycles = 0;
            core.debug_request_vblank();
        }
        let c = core.debug_step();
        cycles += c;
        let (pc, _dar, sr, _a0) = core.debug_cpu_state();
        let (_w, reads) = core.debug_qram_logs();
        let len = reads.len();
        if len != last_len {
            if let Some(&addr) = reads.last() {
                if addr >= 0x00f1_e000 {
                    let v = core.debug_bus_read(addr);
                    println!("step PC={pc:06X} SR={sr:04X} read {addr:06X} -> {v:02X}");
                    seen += 1;
                    if seen >= 60 {
                        break;
                    }
                }
            }
            last_len = len;
        }
    }
    println!("done, {seen} qram reads observed");
    let (wlog, rlog) = core.debug_qram_logs();
    println!("writes={} reads={}", wlog.len(), rlog.len());
    if let Some((a, v)) = wlog.last() {
        println!("last write {a:06X}={v:02X}");
    }
}
