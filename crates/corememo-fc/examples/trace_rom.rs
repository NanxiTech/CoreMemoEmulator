//! 调试用：逐条指令跟踪 ROM 执行，在指定帧数/指令数内打印 PC 轨迹。
//!
//! 用法：
//! ```text
//! cargo run -p corememo-fc --example trace_rom -- <rom.nes> [--max-frames N] [--from-frame N] [--limit N]
//! ```
use corememo_fc::cart::Cart;
use corememo_fc::Nes;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = &args[0];
    let mut max_frames: u32 = 10;
    let mut from_frame: u32 = 0;
    let mut limit: u32 = 3000;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--max-frames" => {
                i += 1;
                max_frames = args[i].parse().unwrap();
            }
            "--from-frame" => {
                i += 1;
                from_frame = args[i].parse().unwrap();
            }
            "--limit" => {
                i += 1;
                limit = args[i].parse().unwrap();
            }
            _ => {}
        }
        i += 1;
    }
    let data = std::fs::read(path).expect("read rom");
    let cart = Cart::from_ines(&data).expect("parse rom");
    let mut nes = Nes::new(cart);
    let mut printed = 0u32;
    let mut frame = 0u32;
    loop {
        let pc = nes.cpu.pc;
        let op = nes.peek_cpu(pc);
        if frame >= from_frame && printed < limit {
            println!(
                "f{:02} PC=${:04X} op={:02X} A={:02X} X={:02X} Y={:02X} SP={:02X} P={:02X} | ctrl={:02X} mask={:02X} st={:02X} line={} dot={}",
                frame, pc, op, nes.cpu.a, nes.cpu.x, nes.cpu.y, nes.cpu.sp, nes.cpu.p,
                nes.ppu.ctrl, nes.ppu.mask, nes.ppu.status, nes.ppu.scanline, nes.ppu.dot
            );
            printed += 1;
        }
        nes.step_instruction();
        if nes.ppu.frame_complete {
            nes.ppu.frame_complete = false;
            frame += 1;
            if frame > max_frames {
                break;
            }
            println!("--- frame {} done, total_cycles={} PC=${:04X} ---", frame, nes.total_cycles, nes.cpu.pc);
        }
    }
}
