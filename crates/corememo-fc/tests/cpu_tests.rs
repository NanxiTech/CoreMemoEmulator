//! 6502 CPU 指令语义与时序测试（直接驱动 `Cpu::step`，使用平坦 64KB 测试总线）。

mod common;

use corememo_fc::bus::Bus;
use corememo_fc::cpu::*;

struct TestBus {
    mem: [u8; 0x10000],
    nmi: bool,
    irq: bool,
}

impl TestBus {
    fn new() -> Self {
        Self { mem: [0; 0x10000], nmi: false, irq: false }
    }
}

impl Bus for TestBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }
    fn write(&mut self, addr: u16, val: u8) {
        self.mem[addr as usize] = val;
    }
    fn take_nmi(&mut self) -> bool {
        std::mem::replace(&mut self.nmi, false)
    }
    fn irq_line(&self) -> bool {
        self.irq
    }
}

fn setup(prog: &[u8]) -> (Cpu, TestBus) {
    let mut bus = TestBus::new();
    bus.mem[0x0200..0x0200 + prog.len()].copy_from_slice(prog);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0200;
    cpu.sp = 0xFF;
    cpu.p = 0x24;
    (cpu, bus)
}

/// 连续执行直到 `n` 条指令，返回累计周期。
fn run(cpu: &mut Cpu, bus: &mut TestBus, n: usize) -> u32 {
    let mut total = 0;
    for _ in 0..n {
        total += cpu.step(bus);
    }
    total
}

#[test]
fn load_store_all_addressing_modes() {
    // LDA #$42; STA $0200 ; LDX #$05 ; LDA #$01 ; STA $10 ; LDA #$7F ; STA $12
    // LDA $12 ; STA $0300
    // LDA ($10,X)  -> zp[$15/$16] = $0400 -> value
    // LDY #$03 ; STA ($10),Y -> ($0400)+3
    // LDX #$02 ; LDA $10,X -> $12
    let prog = [
        0xA9, 0x00, 0x85, 0x10, // LDA #$00; STA $10
        0xA9, 0x04, 0x85, 0x11, // LDA #$04; STA $11      -> ($10) = $0400
        0xA0, 0x03, 0xA9, 0x99, 0x91, 0x10, // LDY #$03; LDA #$99; STA ($10),Y -> $0403 = $99
        0xA2, 0x05, // LDX #$05
        0xA9, 0x00, 0x85, 0x15, // LDA #$00; STA $15
        0xA9, 0x04, 0x85, 0x16, // LDA #$04; STA $16      -> ($15) = $0400
        0xA1, 0x10, 0x85, 0x20, // LDA ($10,X); STA $20   -> 读取 $0400
        0xA9, 0x55, 0x85, 0x12, // LDA #$55; STA $12
        0xA2, 0x02, // LDX #$02
        0xB5, 0x10, 0x85, 0x21, // LDA $10,X; STA $21     -> 读取 $12
    ];
    let (mut cpu, mut bus) = setup(&prog);
    bus.mem[0x0400] = 0xAB;
    run(&mut cpu, &mut bus, 19);
    assert_eq!(bus.mem[0x0403], 0x99, "STA ($10),Y 应写入 $0403");
    assert_eq!(bus.mem[0x20], 0xAB, "LDA ($10,X) 应读取 $0400");
    assert_eq!(bus.mem[0x21], 0x55, "LDA $10,X 应读取 $12");
}

#[test]
fn zero_page_index_wraps() {
    // LDX #$01 ; LDA $FF,X  -> 读 $00
    let mut bus = TestBus::new();
    bus.mem[0] = 0x77;
    bus.mem[0x0200..0x0204].copy_from_slice(&[0xA2, 0x01, 0xB5, 0xFF]);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0200;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.a, 0x77);
}

#[test]
fn adc_sbc_flags() {
    // CLC; LDA #$50; ADC #$50 -> 0xA0, V=1, C=0, N=1
    let (mut cpu, mut bus) = setup(&[0x18, 0xA9, 0x50, 0x69, 0x50]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0xA0);
    assert_eq!(cpu.p & FLAG_V, FLAG_V);
    assert_eq!(cpu.p & FLAG_C, 0);
    assert_eq!(cpu.p & FLAG_N, FLAG_N);

    // CLC; LDA #$FF; ADC #$01 -> 0x00, C=1, Z=1
    let (mut cpu, mut bus) = setup(&[0x18, 0xA9, 0xFF, 0x69, 0x01]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);
    assert_eq!(cpu.p & FLAG_Z, FLAG_Z);

    // SEC; LDA #$05; SBC #$03 -> 0x02, C=1
    let (mut cpu, mut bus) = setup(&[0x38, 0xA9, 0x05, 0xE9, 0x03]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x02);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);

    // CLC; LDA #$05; SBC #$03 -> 0x01, C=1 (借位被 C=0 额外减去)
    let (mut cpu, mut bus) = setup(&[0x18, 0xA9, 0x05, 0xE9, 0x03]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x01);

    // SEC; LDA #$00; SBC #$01 -> 0xFF, C=0（借位）, N=1
    let (mut cpu, mut bus) = setup(&[0x38, 0xA9, 0x00, 0xE9, 0x01]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0xFF);
    assert_eq!(cpu.p & FLAG_C, 0);
    assert_eq!(cpu.p & FLAG_N, FLAG_N);
}

#[test]
fn decimal_flag_is_ignored_on_nintendo_cpu() {
    // SED; CLC; LDA #$09; ADC #$01 -> 0x0A（而非 BCD 的 0x10）
    let (mut cpu, mut bus) = setup(&[0xF8, 0x18, 0xA9, 0x09, 0x69, 0x01]);
    run(&mut cpu, &mut bus, 4);
    assert_eq!(cpu.a, 0x0A);
}

#[test]
fn logic_shift_rotate() {
    // LDA #$81; ASL A -> 0x02 C=1; LSR A -> 0x01 C=0; SEC; ROR A -> 0x80 C=1; ROL A -> 0x01 C=1
    let (mut cpu, mut bus) = setup(&[0xA9, 0x81, 0x0A, 0x4A]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x01);
    assert_eq!(cpu.p & FLAG_C, 0);

    let (mut cpu, mut bus) = setup(&[0xA9, 0x01, 0x38, 0x6A]); // SEC; ROR A
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x80);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);

    let (mut cpu, mut bus) = setup(&[0x38, 0xA9, 0x80, 0x2A]); // SEC; LDA #$80; ROL A
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x01);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);
}

#[test]
fn compare_and_branch_cycles() {
    // LDX #$00; loop: INX; CPX #$05; BNE loop
    let mut a = common::Asm::new(0x0200);
    a.ldx_imm(0x00)
        .label("loop")
        .inx()
        .cpx_imm(0x05)
        .bne("loop");
    let (code, _) = a.finish();
    let (mut cpu, mut bus) = setup(&code);
    // LDX(2) + 4×(INX 2 + CPX 2 + BNE 3) + INX 2 + CPX 2 + BNE 2 = 2 + 28 + 6 = 36
    let cycles = run(&mut cpu, &mut bus, 1 + 4 * 3 + 3);
    assert_eq!(cpu.x, 5);
    assert_eq!(cycles, 36);
    assert_eq!(cpu.p & FLAG_Z, FLAG_Z);
}

#[test]
fn branch_page_cross_extra_cycle() {
    // 在 $02F0 处放 BNE 向前跳到 $0300 之后，跨页应 4 周期
    let mut bus = TestBus::new();
    bus.mem[0x02F0] = 0xD0; // BNE
    bus.mem[0x02F1] = 0x20; // +0x20 -> $0312（跨页）
    let mut cpu = Cpu::new();
    cpu.pc = 0x02F0;
    cpu.p = 0x24; // Z=0
    let c = cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x0312);
    assert_eq!(c, 4);
}

#[test]
fn jsr_rts_and_stack() {
    // 0200: JSR $0210 ; 0203: LDA #$01 ; 0205: STA $30 ; 0208: JMP $0208 (break)
    // 0210: LDA #$5A ; 0212: PHA ; 0213: PLA ; 0214: RTS
    let mut bus = TestBus::new();
    bus.mem[0x0200..0x0206].copy_from_slice(&[0x20, 0x10, 0x02, 0xA9, 0x01, 0x8D]);
    bus.mem[0x0206..0x0208].copy_from_slice(&[0x30, 0x00]);
    bus.mem[0x0208..0x020B].copy_from_slice(&[0x4C, 0x08, 0x02]);
    bus.mem[0x0210..0x0215].copy_from_slice(&[0xA9, 0x5A, 0x48, 0x68, 0x60]);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0200;
    cpu.sp = 0xFF;
    // JSR(6) + LDA(2) + PHA(3) + PLA(4) + RTS(6) + LDA(2) + STA(4)
    let c = run(&mut cpu, &mut bus, 7);
    assert_eq!(cpu.a, 0x01);
    assert_eq!(bus.mem[0x30], 0x01);
    assert_eq!(cpu.sp, 0xFF);
    assert_eq!(c, 27);
}

#[test]
fn php_plp_b_flag_handling() {
    // SEC; PHP; CLC; PLP -> 恢复 C=1，且 bit5 恒为 1、bit4 被忽略
    let (mut cpu, mut bus) = setup(&[0x38, 0x08, 0x18, 0x28]);
    run(&mut cpu, &mut bus, 4);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);
    assert_eq!(cpu.p & FLAG_U, FLAG_U);
    assert_eq!(cpu.p & FLAG_B, 0);
}

#[test]
fn brk_and_rti() {
    let mut bus = TestBus::new();
    bus.mem[0x0300..0x0302].copy_from_slice(&[0x00, 0xEA]); // BRK
    bus.mem[0xFFFE] = 0x00;
    bus.mem[0xFFFF] = 0x04; // IRQ/BRK vector -> $0400
    bus.mem[0x0400..0x0403].copy_from_slice(&[0x48 /*PHP*/, 0x68 /*PLA*/, 0x40 /*RTI*/]);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0300;
    cpu.sp = 0xFF;
    cpu.p = 0x24;
    let c1 = cpu.step(&mut bus);
    assert_eq!(c1, 7);
    assert_eq!(cpu.pc, 0x0400);
    assert_eq!(bus.mem[0x01FF], 0x03, "压栈 PC 高字节");
    assert_eq!(bus.mem[0x01FE], 0x02, "压栈 PC 低字节应为 BRK+2");
    assert_eq!(bus.mem[0x01FD] & (FLAG_B | FLAG_U), FLAG_B | FLAG_U);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.pc, 0x0302);
    assert_eq!(cpu.sp, 0xFF);
    assert_eq!(cpu.p & FLAG_B, 0);
}

#[test]
fn nmi_irq_priority_and_vectors() {
    let mut bus = TestBus::new();
    // $0500: NMI handler -> LDA #$11; RTI
    bus.mem[0x0500..0x0503].copy_from_slice(&[0xA9, 0x11, 0x40]);
    // $0600: IRQ handler -> LDA #$22; RTI
    bus.mem[0x0600..0x0603].copy_from_slice(&[0xA9, 0x22, 0x40]);
    bus.mem[0xFFFA] = 0x00;
    bus.mem[0xFFFB] = 0x05;
    bus.mem[0xFFFE] = 0x00;
    bus.mem[0xFFFF] = 0x06;
    bus.mem[0x0400..0x0402].copy_from_slice(&[0xEA, 0xEA]); // NOP NOP

    let mut cpu = Cpu::new();
    cpu.pc = 0x0400;
    cpu.sp = 0xFF;
    cpu.p = 0x20; // I=0

    // IRQ 与 NMI 同时挂起时优先响应 NMI
    bus.irq = true;
    bus.nmi = true;
    let c = cpu.step(&mut bus);
    assert_eq!(c, 7);
    assert_eq!(cpu.pc, 0x0500);
    assert_eq!(cpu.a, 0); // 尚未执行 handler
    // NMI handler: LDA #$11; RTI -> 回到 0400，此时 IRQ 仍挂起
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.a, 0x11);
    assert_eq!(cpu.pc, 0x0400);
    // I 被 RTI 恢复为 0 -> 响应 IRQ
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x0600);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.a, 0x22);
    assert_eq!(cpu.pc, 0x0400);
    bus.irq = false;

    // I=1 时屏蔽 IRQ
    bus.irq = true;
    cpu.p |= FLAG_I;
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x0401);
}

#[test]
fn jmp_indirect_page_wrap_bug() {
    let mut bus = TestBus::new();
    bus.mem[0x02FF] = 0x34;
    bus.mem[0x0200] = 0x12; // 高字节应取自 $0200 而不是 $0300
    bus.mem[0x0300] = 0x99;
    bus.mem[0x0400..0x0403].copy_from_slice(&[0x6C, 0xFF, 0x02]);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0400;
    let c = cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x1234);
    assert_eq!(c, 5);
}

#[test]
fn unofficial_lax_sax_dcp_isc() {
    // LDA #$00; STA $40; LDA #$F0; STA $41
    // LDX #$40; LDA #$0F; SAX $42 -> $42 = 0x00
    // LAX $41 -> A=X=0xF0
    // DCP $42: $42 先减 1 再与 A 比较
    let mut bus = TestBus::new();
    bus.mem[0x40] = 0x10;
    bus.mem[0x41] = 0xF0;
    bus.mem[0x0200..0x020C].copy_from_slice(&[
        0xA2, 0x40, // LDX #$40
        0xA9, 0x0F, // LDA #$0F
        0x87, 0x42, // SAX $42  -> 0x40 & 0x0F = 0x00
        0xA7, 0x41, // LAX $41 -> A=X=0xF0
        0xC7, 0x40, // DCP $40 -> $40=0x0F, CMP 0x0F with A=0xF0 -> C=1,Z=0
        0xE7, 0x40, // ISC $40 -> $40=0x10, SBC 0x10 with A=0xF0, C=1 -> A=0xE0
    ]);
    let mut cpu = Cpu::new();
    cpu.pc = 0x0200;
    run(&mut cpu, &mut bus, 4);
    assert_eq!(bus.mem[0x42], 0x00);
    assert_eq!(cpu.a, 0xF0);
    assert_eq!(cpu.x, 0xF0);
    cpu.step(&mut bus);
    assert_eq!(bus.mem[0x40], 0x0F);
    assert_eq!(cpu.p & FLAG_C, FLAG_C);
    cpu.step(&mut bus);
    assert_eq!(bus.mem[0x40], 0x10);
    assert_eq!(cpu.a, 0xE0);
}

#[test]
fn page_cross_cycle_penalty() {
    // LDA $80FF,X（X=1）-> $8100，5 周期；X=0 时不跨页 4 周期
    let mut bus = TestBus::new();
    bus.mem[0x8100] = 0x42;
    bus.mem[0x80FF] = 0x24;
    bus.mem[0x0200..0x0204].copy_from_slice(&[0xBD, 0xFF, 0x80, 0xEA]); // LDA $80FF,X
    let mut cpu = Cpu::new();
    cpu.pc = 0x0200;
    cpu.x = 0;
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.a, 0x24);
    cpu.pc = 0x0200;
    cpu.x = 1;
    assert_eq!(cpu.step(&mut bus), 5);
    assert_eq!(cpu.a, 0x42);
}

#[test]
fn reset_vector_and_state() {
    let mut bus = TestBus::new();
    bus.mem[0xFFFC] = 0x00;
    bus.mem[0xFFFD] = 0x80;
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    assert_eq!(cpu.pc, 0x8000);
    assert_eq!(cpu.sp, 0xFD);
    assert_eq!(cpu.p & FLAG_I, FLAG_I);
}

#[test]
fn inc_dec_and_transfers() {
    // LDX #$FF; INX -> 0; DEX -> FF; TXS; LDY #$03; DEY -> 2; TYA; TAX
    let (mut cpu, mut bus) = setup(&[0xA2, 0xFF, 0xE8, 0xCA, 0x9A, 0xA0, 0x03, 0x88, 0x98, 0xAA]);
    run(&mut cpu, &mut bus, 4);
    assert_eq!(cpu.x, 0xFF);
    assert_eq!(cpu.sp, 0xFF);
    run(&mut cpu, &mut bus, 5);
    assert_eq!(cpu.y, 0x02);
    assert_eq!(cpu.a, 0x02);
    assert_eq!(cpu.x, 0x02);
}
