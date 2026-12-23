//! FC 核心整机集成测试：用自制的 NROM 测试 ROM 验证 PPU 渲染、NMI、手柄、精灵与即时存档。

mod common;

use common::{basic_chr, make_ines, prg_from_code, Asm};
use corememo_core::{button, Core, CoreError};
use corememo_fc::palette::NES_PALETTE;
use corememo_fc::FcCore;

const PAL_ADDR: u16 = 0x8800;

/// 32 字节调色板：bg pal0 使用 0x16/0x2A/0x12，精灵 pal0 的 color1 为 0x06。
const PAL: [u8; 32] = [
    0x0F, 0x16, 0x2A, 0x12, // 背景调色板 0
    0x0F, 0x11, 0x21, 0x31, // 背景调色板 1
    0x0F, 0x14, 0x24, 0x34, // 背景调色板 2
    0x0F, 0x17, 0x27, 0x37, // 背景调色板 3
    0x0F, 0x06, 0x16, 0x26, // 精灵调色板 0
    0x0F, 0x0A, 0x1A, 0x2A, // 精灵调色板 1
    0x0F, 0x09, 0x19, 0x29, // 精灵调色板 2
    0x0F, 0x02, 0x12, 0x22, // 精灵调色板 3
];

/// 构建测试 ROM：
/// * 载入调色板、在名称表写若干背景块、开启 NMI 与背景渲染；
/// * (可选) 放置 sprite 0 与背景重叠，主循环轮询 sprite 0 hit 并写 $02=1；
/// * NMI 中累加帧计数 $00，选通手柄并读取 A 键写入 $01。
fn build_rom(with_sprites: bool) -> Vec<u8> {
    let mut a = Asm::new(0x8000);

    a.label("reset")
        .sei()
        .cld()
        .ldx_imm(0xFF)
        .txs()
        .inx()
        .stx_abs(0x2000)
        .stx_abs(0x2001)
        .bit_abs(0x2002)
        .label("vblank1")
        .bit_abs(0x2002)
        .bpl("vblank1");

    // 上传 32 字节调色板
    a.lda_imm(0x3F).sta_abs(0x2006);
    a.lda_imm(0x00).sta_abs(0x2006);
    a.ldx_imm(0x00);
    a.label("pal_loop")
        .lda_absx(PAL_ADDR)
        .sta_abs(0x2007)
        .inx()
        .cpx_imm(0x20)
        .bne("pal_loop");

    // 名称表写入助手：设置 PPUADDR 后写入一个 tile 编号
    let mut write_tile = |addr: u16, tile: u8| {
        a.lda_imm((addr >> 8) as u8).sta_abs(0x2006);
        a.lda_imm((addr & 0xFF) as u8).sta_abs(0x2006);
        a.lda_imm(tile).sta_abs(0x2007);
    };
    write_tile(0x2062, 0x01); // (col 2, row 3) tile 1
    write_tile(0x20A4, 0x02); // (col 4, row 5) tile 2
    if with_sprites {
        write_tile(0x2045, 0x01); // (col 5, row 2) tile 1
        write_tile(0x2065, 0x01); // (col 5, row 3) tile 1
        // 直接写 OAM：sprite 0 位于 (x=40, y=19)，tile 4，属性 0
        a.lda_imm(0x00).sta_abs(0x2003);
        for v in [19u8, 4, 0, 40] {
            a.lda_imm(v).sta_abs(0x2004);
        }
        // 其余精灵移到屏幕外（Y=$F0）
        a.ldx_imm(252);
        a.label("oam_clear").lda_imm(0xF0).sta_abs(0x2004).dex().bne("oam_clear");
    }

    // 滚动归零，开启 NMI 与渲染
    a.lda_imm(0x00).sta_abs(0x2005).sta_abs(0x2005);
    a.lda_imm(0x80).sta_abs(0x2000);
    a.lda_imm(if with_sprites { 0x1E } else { 0x0A }).sta_abs(0x2001);

    if with_sprites {
        // 等待 sprite 0 hit（$2002 bit6 -> V 标志），然后写 $02 = 1
        a.label("wait_hit").bit_abs(0x2002).bvc("wait_hit");
        a.lda_imm(0x01).sta_zp(0x02);
    }
    a.label("spin").jmp_l("spin");

    // NMI：帧计数 + 读取 1P 的 A 键
    a.label("nmi")
        .pha()
        .inc_zp(0x00)
        .lda_imm(0x01)
        .sta_abs(0x4016)
        .lda_imm(0x00)
        .sta_abs(0x4016)
        .lda_abs(0x4016)
        .and_imm(0x01)
        .sta_zp(0x01)
        .pla()
        .rti();

    let (code, labels) = a.finish();
    let mut prg = vec![0xEAu8; 0x8000];
    prg[..code.len()].copy_from_slice(&code);
    prg[(PAL_ADDR - 0x8000) as usize..(PAL_ADDR - 0x8000) as usize + 32].copy_from_slice(&PAL);
    let nmi = labels["nmi"];
    let reset = labels["reset"];
    let spin = labels["spin"];
    prg[0x7FFA] = nmi as u8;
    prg[0x7FFB] = (nmi >> 8) as u8;
    prg[0x7FFC] = reset as u8;
    prg[0x7FFD] = (reset >> 8) as u8;
    prg[0x7FFE] = spin as u8;
    prg[0x7FFF] = (spin >> 8) as u8;

    make_ines(&prg, &basic_chr(), 0, 0)
}

fn loaded(rom: &[u8]) -> FcCore {
    let mut core = FcCore::new();
    core.load_rom(rom).unwrap();
    core
}

#[test]
fn renders_background_tiles() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);
    core.run_frame(&[0; 4]);
    core.run_frame(&[0; 4]);
    core.run_frame(&[0; 4]);

    let nes = core.nes().unwrap();
    assert_eq!(nes.ppu.palette[1], 0x16);
    assert_eq!(nes.ppu.palette[0x11], 0x06);

    let fb = &nes.fb;
    // (col 2, row 3) 的 tile 1：x 16..23, y 24..31
    for y in 24..32 {
        for x in 16..24 {
            assert_eq!(fb[y * 256 + x], NES_PALETTE[0x16], "tile1 像素 ({x},{y})");
        }
    }
    // (col 4, row 5) 的 tile 2：x 32..39, y 40..47
    assert_eq!(fb[40 * 256 + 32], NES_PALETTE[0x2A]);
    assert_eq!(fb[47 * 256 + 39], NES_PALETTE[0x2A]);
    // 未被覆盖的位置显示背景色
    assert_eq!(fb[0], NES_PALETTE[0x0F]);
    assert_eq!(fb[24 * 256 + 8], NES_PALETTE[0x0F]);
    assert_eq!(fb[24 * 256 + 24], NES_PALETTE[0x0F]);
}

#[test]
fn nmi_counter_and_controller_input() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);

    // 第 1 帧：初始化并开启 NMI（vblank 标志已被清除，本帧不会触发 NMI）
    core.run_frame(&[button::A, 0, 0, 0]);
    assert_eq!(core.nes().unwrap().ram[0], 0);
    assert_eq!(core.nes().unwrap().ram[1], 0);

    // 第 2 帧：vblank 触发 NMI，读到 A 键
    core.run_frame(&[button::A, 0, 0, 0]);
    assert_eq!(core.nes().unwrap().ram[0], 1);
    assert_eq!(core.nes().unwrap().ram[1], 1, "NMI 应读到 A 键");

    // 第 3 帧：只按 B，A 键读数应回到 0
    core.run_frame(&[button::B, 0, 0, 0]);
    assert_eq!(core.nes().unwrap().ram[0], 2);
    assert_eq!(core.nes().unwrap().ram[1], 0);
}

#[test]
fn sprite_rendering_and_sprite_zero_hit() {
    let rom = build_rom(true);
    let mut core = loaded(&rom);
    core.run_frame(&[0; 4]);
    core.run_frame(&[0; 4]);
    core.run_frame(&[0; 4]);

    let nes = core.nes().unwrap();
    assert_eq!(nes.ram[2], 1, "主循环应检测到 sprite 0 hit");

    let fb = &nes.fb;
    // 精灵覆盖背景处显示精灵颜色（调色板 $11 = 0x06）
    assert_eq!(fb[20 * 256 + 40], NES_PALETTE[0x06]);
    assert_eq!(fb[23 * 256 + 47], NES_PALETTE[0x06]);
    assert_eq!(fb[24 * 256 + 40], NES_PALETTE[0x06], "精灵覆盖 y=20..27");
    // 精灵下方露出的背景 tile（调色板 0 颜色 1 = 0x16）
    assert_eq!(fb[28 * 256 + 40], NES_PALETTE[0x16]);
    assert_eq!(fb[31 * 256 + 47], NES_PALETTE[0x16]);
    // 精灵左侧紧邻列仍是背景（精灵 x=40 起）
    assert_eq!(fb[20 * 256 + 39], NES_PALETTE[0x0F]);
}

#[test]
fn nmi_raised_on_last_cycle_is_deferred_one_instruction() {
    // 主循环轮询 $2002 的 VBlank 标志（BIT/LDA + BPL），NMI 处理程序也会读 $2002 清标志。
    // 真机 6502 的中断轮询发生在指令最后一个周期之前：若 NMI 恰好在轮询指令之前那条指令的
    // 最后一个周期才拉高，轮询指令仍会先执行并读到 VBlank 置位，之后才响应 NMI。
    // 否则 NMI 处理程序会先清掉标志位，导致轮询循环死等（《荒野大镖客》标题画面卡死）。
    let mut a = Asm::new(0x8000);
    a.label("reset")
        .lda_imm(0x80)
        .sta_abs(0x2000)
        .nop()
        .label("poll")
        .lda_abs(0x2002)
        .bpl("poll")
        .lda_imm(0x01)
        .sta_abs(0x0003)
        .label("spin")
        .jmp_l("spin");
    a.label("nmi")
        .lda_abs(0x2002)
        .inc_zp(0x00)
        .rti();
    let (code, labels) = a.finish();
    let prg = prg_from_code(&code, labels["nmi"], labels["reset"], labels["spin"]);
    let rom = make_ines(&prg, &basic_chr(), 0, 0);
    let mut core = loaded(&rom);
    let nes = core.nes_mut().unwrap();

    // reset 段前两条指令：LDA #$80（2 周期）、STA $2000（4 周期），此后 PC 指向 NOP
    assert_eq!(nes.step_instruction(), 2);
    assert_eq!(nes.step_instruction(), 4);
    let nop_pc = labels["poll"] - 1;
    assert_eq!(nes.cpu.pc, nop_pc);
    assert_eq!(nes.ppu.ctrl & 0x80, 0x80, "NMI 已使能");
    assert_eq!(nes.ppu.status & 0x80, 0, "VBlank 尚未置位");

    // 把 PPU 摆到：NOP（2 周期 = 6 dot）的最后一个 dot 恰好进入 VBlank。
    // (240, 336) 经 6 次 step -> (241, 1)，即第 6 次推进时置 VBlank 状态与 NMI 锁存。
    nes.ppu.scanline = 240;
    nes.ppu.dot = 336;
    nes.ppu.odd_frame = false;
    assert_eq!(nes.step_instruction(), 2);
    assert_eq!((nes.ppu.scanline, nes.ppu.dot), (241, 1));
    assert!(nes.ppu.nmi_latch, "NMI 锁存应在 NOP 的最后一个周期被拉高");

    // 下一条必须仍是主循环的轮询指令 `LDA $2002`，而不是中断序列（7 周期）
    let poll_pc = labels["poll"];
    assert_eq!(nes.cpu.pc, poll_pc);
    assert_eq!(nes.step_instruction(), 4, "应执行 LDA abs 而非 7 周期的中断序列");
    assert_eq!(nes.cpu.pc, poll_pc + 3, "延迟一条指令后停在 BPL 处");
    assert_eq!(nes.cpu.a & 0x80, 0x80, "轮询指令必须读到 VBlank 标志");
    assert_eq!(nes.ram[0], 0, "此刻 NMI 处理程序尚未执行");

    // 随后才响应被延迟的 NMI：进入处理程序、读 $2002 并累加帧计数
    let mut guard = 0;
    while nes.ram[0] == 0 {
        nes.step_instruction();
        guard += 1;
        assert!(guard < 32, "被延迟的 NMI 未被响应");
    }
    // NMI 返回后主循环依据轮询读到的 N 标志退出等待，写入 $03 = 1
    for _ in 0..16 {
        nes.step_instruction();
    }
    assert_eq!(nes.ram[3], 1, "主循环应跳出轮询并写入 $03=1");
}

#[test]
fn frame_cycle_count_is_reasonable() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);
    for _ in 0..4 {
        let cycles = core.nes_mut().unwrap().run_frame(&[0; 4]);
        // NTSC 一帧约 29780.5 个 CPU 周期
        assert!((29700..=29860).contains(&cycles), "一帧 CPU 周期数异常: {cycles}");
    }
}

#[test]
fn audio_is_produced_each_frame() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);
    let mut audio = Vec::new();
    core.run_frame(&[0; 4]);
    core.take_audio(&mut audio);
    // 48000 Hz / 60.0988 fps ≈ 798.7 个立体声采样
    let frames = audio.len() / 2;
    assert!((790..=808).contains(&frames), "单帧音频采样数异常: {frames}");
    // 静音场景（未开启任何声道）输出应接近 0
    let peak = audio.iter().map(|s| s.abs()).max().unwrap_or(0);
    assert!(peak < 50, "静音时输出过大: {peak}");
    // take_audio 应清空内部缓冲
    let len_before = audio.len();
    core.take_audio(&mut audio);
    assert_eq!(audio.len(), len_before);
}

#[test]
fn take_audio_output_len_is_stable() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);
    let mut audio = Vec::new();
    core.run_frame(&[0; 4]);
    core.take_audio(&mut audio);
    let first = audio.len();
    audio.clear();
    core.run_frame(&[0; 4]);
    core.take_audio(&mut audio);
    // 帧边界以 3 个 PPU dot 为步长推进，单帧 CPU 周期可能有 ±1 的抖动，采样数允许小幅浮动
    assert!((1590..=1606).contains(&audio.len()), "单帧音频采样数异常: {}", audio.len());
    assert!((audio.len() as i32 - first as i32).abs() <= 4);
}

#[test]
fn save_state_roundtrip_is_deterministic() {
    let rom = build_rom(true);
    let mut core = loaded(&rom);
    for _ in 0..4 {
        core.run_frame(&[button::A, 0, 0, 0]);
    }

    // 先清空音频缓冲，避免存档点之前的残留采样干扰对比
    let mut discard = Vec::new();
    core.take_audio(&mut discard);
    let state = core.save_state().unwrap();
    assert!(state.len() > 3000, "存档过小: {}", state.len());

    let inputs = [
        [button::A, 0, 0, 0],
        [button::B, 0, 0, 0],
        [button::A | button::RIGHT, 0, 0, 0],
        [0, 0, 0, 0],
        [button::START, 0, 0, 0],
    ];
    let mut fb_a = Vec::new();
    let mut audio_a = Vec::new();
    for input in &inputs {
        core.run_frame(input);
        core.take_audio(&mut audio_a);
    }
    fb_a.extend_from_slice(core.framebuffer());

    // 恢复到存档点后重复同样的输入，画面与音频必须逐字节一致
    core.load_state(&state).unwrap();
    let mut fb_b = Vec::new();
    let mut audio_b = Vec::new();
    for input in &inputs {
        core.run_frame(input);
        core.take_audio(&mut audio_b);
    }
    fb_b.extend_from_slice(core.framebuffer());

    assert_eq!(fb_a, fb_b, "读档后重放的画面应与原路径完全一致");
    assert_eq!(audio_a.len(), audio_b.len(), "读档后音频采样数应一致: {} vs {}", audio_a.len(), audio_b.len());
    if let Some(pos) = audio_a.iter().zip(audio_b.iter()).position(|(x, y)| x != y) {
        panic!("音频在采样 {} 处不一致: {} vs {}", pos, audio_a[pos], audio_b[pos]);
    }
}

#[test]
fn load_state_rejects_garbage() {
    let rom = build_rom(false);
    let mut core = loaded(&rom);
    core.run_frame(&[0; 4]);
    let err = core.load_state(b"not a state").unwrap_err();
    assert!(matches!(err, CoreError::InvalidState(_)));
    // 错误的版本号
    let mut state = core.save_state().unwrap();
    state[4] = 0xFF;
    let err = core.load_state(&state).unwrap_err();
    assert!(matches!(err, CoreError::InvalidState(_)));
    // 加载失败不应破坏当前运行状态
    core.run_frame(&[0; 4]);
    assert_eq!(core.nes().unwrap().ram[0], 1);
}

/// 构造一个只显示单个精灵的 ROM：tile 4 的低位平面为 `$0F`（左半 4 列有图案、
/// 右半 4 列空），精灵 0 位于 (x=40,y=19)，属性由 `attr` 指定。
fn build_sprite_flip_rom(attr: u8) -> Vec<u8> {
    let mut a = Asm::new(0x8000);
    a.label("reset")
        .sei()
        .cld()
        .ldx_imm(0xFF)
        .txs()
        .inx()
        .stx_abs(0x2000)
        .stx_abs(0x2001) // 背景/精灵关闭，仅载入数据
        .bit_abs(0x2002)
        .label("vblank1")
        .bit_abs(0x2002)
        .bpl("vblank1");

    // 调色板：精灵 pal0 color1 = 0x06
    a.lda_imm(0x3F).sta_abs(0x2006);
    a.lda_imm(0x00).sta_abs(0x2006);
    a.ldx_imm(0x00);
    a.label("pal_loop")
        .lda_absx(PAL_ADDR)
        .sta_abs(0x2007)
        .inx()
        .cpx_imm(0x20)
        .bne("pal_loop");

    // 清名称表（全部 tile 0 = 空），属性表全 0
    a.lda_imm(0x20).sta_abs(0x2006);
    a.lda_imm(0x00).sta_abs(0x2006);
    a.ldx_imm(0x00);
    a.label("clr").lda_imm(0x00).sta_abs(0x2007).inx().cpx_imm(0x00).bne("clr");

    // OAM：sprite0 (x=40,y=19,tile4,attr)，其余移出屏幕
    a.lda_imm(0x00).sta_abs(0x2003);
    for v in [19u8, 4, attr, 40] {
        a.lda_imm(v).sta_abs(0x2004);
    }
    a.ldx_imm(252);
    a.label("oam_clear").lda_imm(0xF0).sta_abs(0x2004).dex().bne("oam_clear");

    // 滚动 0，开启精灵渲染（mask=0x10），不等待 sprite0 hit（背景空）
    a.lda_imm(0x00).sta_abs(0x2005).sta_abs(0x2005);
    a.lda_imm(0x00).sta_abs(0x2000);
    a.lda_imm(0x10).sta_abs(0x2001);
    a.label("spin").jmp_l("spin");

    a.label("nmi").rti();

    let (code, labels) = a.finish();
    let mut prg = vec![0xEAu8; 0x8000];
    prg[..code.len()].copy_from_slice(&code);
    prg[(PAL_ADDR - 0x8000) as usize..(PAL_ADDR - 0x8000) as usize + 32].copy_from_slice(&PAL);
    let nmi = labels["nmi"];
    let reset = labels["reset"];
    let spin = labels["spin"];
    prg[0x7FFA] = nmi as u8;
    prg[0x7FFB] = (nmi >> 8) as u8;
    prg[0x7FFC] = reset as u8;
    prg[0x7FFD] = (reset >> 8) as u8;
    prg[0x7FFE] = spin as u8;
    prg[0x7FFF] = (spin >> 8) as u8;

    // tile4 低位平面 = 0xF0：图案左半（bit7..4）为 1，右半为 0
    let mut chr = vec![0u8; 8192];
    for row in 0..8 {
        chr[4 * 16 + row] = 0xF0;
    }
    make_ines(&prg, &chr, 0, 0)
}

#[test]
fn sprite_horizontal_flip_mirrors_pattern() {
    // 不翻转：图案左半有像素 -> 精灵屏幕左侧（x=40..43）着色
    let mut core = loaded(&build_sprite_flip_rom(0));
    for _ in 0..3 {
        core.run_frame(&[0; 4]);
    }
    let fb = &core.nes().unwrap().fb;
    let on = |x: usize| fb[20 * 256 + x] == NES_PALETTE[0x06];
    assert!(on(40) && on(41) && on(42) && on(43), "不翻转时左半 4 列应可见");
    assert!(!on(44) && !on(47), "不翻转时右半 4 列应为空");

    // 翻转：图案左半像素镜像到精灵屏幕右侧（x=44..47）
    let mut core = loaded(&build_sprite_flip_rom(0x40));
    for _ in 0..3 {
        core.run_frame(&[0; 4]);
    }
    let fb = &core.nes().unwrap().fb;
    let on = |x: usize| fb[20 * 256 + x] == NES_PALETTE[0x06];
    assert!(!on(40) && !on(43), "翻转后左半 4 列应为空");
    assert!(on(44) && on(45) && on(46) && on(47), "翻转后右半 4 列应可见");
}
