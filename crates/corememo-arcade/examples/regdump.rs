use corememo_arcade::ArcadeCore;
use corememo_core::Core;
use std::fs;

fn bytes(core: &ArcadeCore, base: u32, n: usize) -> Vec<u8> {
    (0..n).map(|i| core.debug_bus_read(base + i as u32)).collect()
}

fn nz(core: &ArcadeCore, base: u32, len: u32) -> usize {
    (0..len).step_by(16).filter(|o| core.debug_bus_read(base + *o) != 0).count()
}

fn main() {
    let data = fs::read("Roms/Arcade/dinoxa.zip").unwrap();
    let max_frame: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(15000);
    let mut core = ArcadeCore::new();
    core.load_rom(&data).unwrap();
    let b = [0u32; 4];
    let mut frame = 0usize;

    for target in [0usize, 1, 10, 100, 500, 1000, 5000, 10000, 15000] {
        if target > max_frame {
            break;
        }
        while frame < target {
            core.run_frame(&b);
            frame += 1;
        }
        let a = core.debug_cps_a();
        let c = core.debug_cps_b();
        let (pc, _dar, sr, _cpsa0) = core.debug_cpu_state();
        let q0 = bytes(&core, 0x00f1_8000, 32);
        let q1 = bytes(&core, 0x00f1_e000, 64);
        let w0 = bytes(&core, 0x00ff_0000, 8);
        let (qcmds, qlast, qenabled) = core.debug_qsound_chip();
        let (zpc, ziff1, zim, zhalt, zirqp, zirqent) = core.debug_z80_flags();
        println!(
            "f={frame:4} pc={pc:06X} sr={sr:04X} z80pc={:04X} z80steps={} irq={} qcmd={} qlast={:02X}/{:04X} qch={} z80=[iff1={} im={} halt={} irqp={} irqent={}]",
            core.debug_z80_pc(),
            core.debug_z80_steps(),
            core.debug_z80_irqs(),
            qcmds,
            qlast.0,
            qlast.1,
            qenabled,
            ziff1,
            zim,
            zhalt,
            zirqp,
            zirqent
        );
        let _ = zpc;
        println!(
            "  cps_a={:04X?} cps_b={:04X?}",
            &a[..8],
            &c[..8]
        );
        if frame == 100 || frame == 5000 {
            let log = core.debug_qsound_cmd_log();
            let s: Vec<String> = log.iter().map(|(a, d)| format!("{a:02X}/{d:04X}")).collect();
            println!("  qlog({})={}", log.len(), s.join(" "));
        }
        if frame == 10 {
            for _ in 0..20 {
                core.run_frame(&b);
            }
            let (qw, qr) = core.debug_qram_logs();
            let ws: Vec<String> = qw.iter().map(|(a, v)| format!("{a:06X}={v:02X}")).collect();
            let rs: Vec<String> = qr.iter().map(|a| format!("{a:06X}")).collect();
            println!("  68000 qram writes logged ({}): {}", qw.len(), ws.join(" "));
            println!("  68000 qram reads logged ({}): {}", qr.len(), rs.join(" "));
        }
        println!(
            "  bases obj={:04X} s1={:04X} s2={:04X} s3={:04X} other={:04X} pal={:04X}",
            a[0], a[1], a[2], a[3], a[4], a[5]
        );
        println!(
            "  scroll s1=({},{}) s2=({},{}) s3=({},{}) vctrl={:04X} layer={:04X} palctl={:04X}",
            a[6] as i16, a[7] as i16, a[8] as i16, a[9] as i16,
            a[10] as i16, a[11] as i16, a[17], c[5], c[2]
        );
        println!("  q0={q0:02X?} q1={q1:02X?} wram0={w0:02X?}");
        println!(
            "  gfx 900000={} 90A000={} 910000={} 920000={}",
            nz(&core, 0x0090_0000, 0x1000),
            nz(&core, 0x0090_a000, 0x1000),
            nz(&core, 0x0091_0000, 0x1000),
            nz(&core, 0x0092_0000, 0x800)
        );
        // 调色板基址 0x14000 字节，对应总线地址 0x914000；背景 pen 0xbff。
        let pal_addr = 0x0091_4000u32 + 0xbff * 2;
        let pal_raw = ((core.debug_bus_read(pal_addr) as u16) << 8)
            | core.debug_bus_read(pal_addr + 1) as u16;
        println!(
            "  pal_base={:04X} pen_bff_raw={:04X} rgb=({},{},{})",
            a[5],
            pal_raw,
            (pal_raw >> 8) & 0xf,
            (pal_raw >> 4) & 0xf,
            pal_raw & 0xf
        );
        for idx in [0x200usize, 0x26f, 0x270, 0x3ff, 0x7ff, 0xbff] {
            let addr = 0x0091_4000u32 + idx as u32 * 2;
            let raw = ((core.debug_bus_read(addr) as u16) << 8)
                | core.debug_bus_read(addr + 1) as u16;
            print!(" pal[{idx:03X}]={raw:04X}");
        }
        println!();
        let obj_off = ((a[0] as usize * 0x100) & 0x3ffff) & !0x7ff;
        let obj_addr = 0x0090_0000u32 + obj_off as u32;
        let mut sprites = String::new();
        let limit = if frame == 500 { 24 } else { 4 };
        for i in 0..limit {
            let o = obj_addr + i * 8;
            let rd = |d: u32| core.debug_bus_read(o + d) as u16;
            let x = (rd(0) << 8) | rd(1);
            let y = (rd(2) << 8) | rd(3);
            let code = (rd(4) << 8) | rd(5);
            let color = (rd(6) << 8) | rd(7);
            sprites.push_str(&format!("({x:03X},{y:03X},{code:04X},{color:04X}) "));
        }
        println!("  obj@{:05X} first: {sprites}", obj_off);
        for (name, base) in [
            ("s1", 0x0090_8000u32),
            ("s2", 0x0090_c000u32),
            ("s3", 0x0091_0000u32),
        ] {
            let mut entries = String::new();
            for i in 0..4 {
                let o = base + i * 4;
                let code = ((core.debug_bus_read(o) as u16) << 8)
                    | core.debug_bus_read(o + 1) as u16;
                let attr = ((core.debug_bus_read(o + 2) as u16) << 8)
                    | core.debug_bus_read(o + 3) as u16;
                entries.push_str(&format!("{code:04X}/{attr:04X} "));
            }
            println!("  {name} first: {entries}");
        }
        if frame == 500 {
            for (name, base, row_bits, bg) in [
                ("s1", 0x0090_8000u32, 5usize, 0x0020u16),
                ("s2", 0x0090_c000u32, 4, 0x5800),
                ("s3", 0x0091_0000u32, 3, 0x1C00),
            ] {
                let mut found = Vec::new();
                for scan in 0..4096usize {
                    let o = base + (scan * 4) as u32;
                    let code = ((core.debug_bus_read(o) as u16) << 8)
                        | core.debug_bus_read(o + 1) as u16;
                    if code != bg && code != 0x1C04 {
                        let row = (scan & ((1 << row_bits) - 1))
                            | ((scan >> 6) & (0x40 - (1 << row_bits)));
                        let col = (scan >> row_bits) & 0x3f;
                        found.push((scan, row, col, code));
                        if found.len() >= 8 {
                            break;
                        }
                    }
                }
                println!("  {name} non-bg: {found:?}");
            }
        }
    }
}
