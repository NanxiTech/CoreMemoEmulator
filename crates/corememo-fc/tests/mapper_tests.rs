//! 卡带解析与 mapper 行为测试。

mod common;

use corememo_fc::cart::patches::{apply, apply_bytes, prg_hash, BytePatch};

use common::make_ines;
use corememo_core::{CoreError, StateReader, StateWriter};
use corememo_fc::cart::{Cart, Mapper, Mirroring};

/// 生成按 8KB 分块编号填充的 PRG（第 n 块所有字节 = n）。
fn prg_with_blocks(blocks_8k: usize) -> Vec<u8> {
    let mut v = vec![0u8; blocks_8k * 8192];
    for i in 0..blocks_8k {
        v[i * 8192..(i + 1) * 8192].fill(i as u8);
    }
    v
}

/// 生成按 4KB 分块编号填充的 CHR。
fn chr_with_blocks(blocks_4k: usize) -> Vec<u8> {
    let mut v = vec![0u8; blocks_4k * 4096];
    for i in 0..blocks_4k {
        v[i * 4096..(i + 1) * 4096].fill(i as u8);
    }
    v
}

/// 生成按 1KB 分块编号填充的 CHR（用于需要精确验证 1KB 银行映射的 mapper）。
fn chr_by_1k(blocks_1k: usize) -> Vec<u8> {
    let mut v = vec![0u8; blocks_1k * 1024];
    for i in 0..blocks_1k {
        v[i * 1024..(i + 1) * 1024].fill(i as u8);
    }
    v
}

fn cart_with(prg_blocks_8k: usize, chr_blocks_4k: usize, mapper: u16, flags6: u8) -> Cart {
    let rom = make_ines(&prg_with_blocks(prg_blocks_8k), &chr_with_blocks(chr_blocks_4k), mapper, flags6);
    Cart::from_ines(&rom).unwrap()
}

/// MMC1 串行寄存器写入：5 位，低位先写。
fn mmc1_write(cart: &mut Cart, addr: u16, value: u8) {
    for i in 0..5 {
        cart.cpu_write(addr, (value >> i) & 1);
    }
}

#[test]
fn header_validation() {
    assert!(matches!(Cart::from_ines(b"short"), Err(CoreError::InvalidRom(_))));
    let bad_magic = [b'X', b'E', b'S', 0x1A, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(matches!(Cart::from_ines(&bad_magic), Err(CoreError::InvalidRom(_))));

    // 不支持的 mapper
    let rom = make_ines(&vec![0u8; 16384], &vec![0u8; 8192], 99, 0);
    match Cart::from_ines(&rom) {
        Err(CoreError::UnsupportedFeature(msg)) => assert!(msg.contains("99"), "{msg}"),
        Ok(_) => panic!("应报不支持 mapper，但解析成功"),
        Err(e) => panic!("错误类型不符: {e:?}"),
    }

    // 文件被截断：PRG 缺失必须拒绝；仅 CHR 缺失时宽松加载并以 0x00 补齐
    // （适配部分裁剪 / 汉化 ROM 的头部 CHR 数量与文件长度不一致）
    let mut rom = make_ines(&vec![0u8; 32768], &vec![0u8; 8192], 0, 0);
    rom.truncate(rom.len() - 100);
    let cart = Cart::from_ines(&rom).expect("仅 CHR 截断应宽松加载");
    assert_eq!(cart.chr.len(), 8192);
    assert!(cart.chr[8192 - 100..].iter().all(|&b| b == 0));
    rom.truncate(16 + 32768 - 100);
    assert!(matches!(Cart::from_ines(&rom), Err(CoreError::InvalidRom(_))));

    // PAL 制式
    let mut rom = make_ines(&vec![0u8; 16384], &vec![0u8; 8192], 0, 0);
    rom[9] = 0x01;
    assert!(matches!(Cart::from_ines(&rom), Err(CoreError::UnsupportedSystem(_))));

    // 电池标志与四屏标志
    let cart = cart_with(2, 2, 0, 0x02 | 0x08);
    assert!(cart.battery);
    assert_eq!(cart.mirroring(), Mirroring::FourScreen);
    assert_eq!(cart.prg_ram.len(), 8192);
}

#[test]
fn trainer_is_skipped() {
    let mut prg = vec![0u8; 16384];
    prg[0] = 0x42;
    let mut rom = make_ines(&prg, &vec![0u8; 8192], 0, 0x04);
    // 在头部与 PRG 之间插入 512 字节 trainer
    let mut with_trainer = Vec::new();
    with_trainer.extend_from_slice(&rom[..16]);
    with_trainer.extend(std::iter::repeat(0xAAu8).take(512));
    with_trainer.extend_from_slice(&rom[16..]);
    rom = with_trainer;
    let mut cart = Cart::from_ines(&rom).unwrap();
    assert_eq!(cart.cpu_read(0x8000), 0x42);
}

#[test]
fn nes2_mapper_high_bits() {
    // NES 2.0 头：flags7 bit2-3 = 0b10；mapper 高 4 位在 byte8 低 4 位
    let mut rom = make_ines(&vec![0u8; 16384], &vec![0u8; 8192], 0, 0);
    rom[7] = 0x08;
    rom[8] = 0x01; // mapper = 0x100
    match Cart::from_ines(&rom) {
        Err(CoreError::UnsupportedFeature(msg)) => assert!(msg.contains("256"), "{msg}"),
        Ok(_) => panic!("应报不支持 mapper 256"),
        Err(e) => panic!("错误类型不符: {e:?}"),
    }
    rom[8] = 0x00;
    assert!(Cart::from_ines(&rom).is_ok());
}

#[test]
fn nrom_mapping() {
    // 16KB PRG：$8000 与 $C000 镜像
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(2), &chr_with_blocks(2), 0, 0)).unwrap();
    assert_eq!(cart.cpu_read(0x8000), 0); // 8KB 块 0
    assert_eq!(cart.cpu_read(0xBFFF), 1); // 同一 16KB 银行的后半 -> 8KB 块 1
    assert_eq!(cart.cpu_read(0xC000), 0); // 镜像回 $8000
    assert_eq!(cart.cpu_read(0xFFFF), 1);

    // 32KB PRG：$8000 -> 块 0，$C000 -> 块 2
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(4), &chr_with_blocks(2), 0, 0)).unwrap();
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 2);
    assert_eq!(cart.ppu_read(0x0000), 0);
    assert_eq!(cart.ppu_read(0x1000), 1);
    // CHR ROM 写入应被忽略
    cart.ppu_write(0x0000, 0x99);
    assert_eq!(cart.ppu_read(0x0000), 0);
}

#[test]
fn uxrom_mapping() {
    // 128KB = 8 个 16KB 银行；write 选择 $8000 银行，$C000 固定最后一块
    let mut cart = cart_with(16, 0, 2, 0);
    assert!(cart.chr_is_ram);
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 14);
    cart.cpu_write(0x8000, 3);
    assert_eq!(cart.cpu_read(0x8000), 6);
    assert_eq!(cart.cpu_read(0xBFFF), 7);
    assert_eq!(cart.cpu_read(0xC000), 14);
    cart.cpu_write(0xFFFF, 0x0F); // 越界银行号回绕到 7
    assert_eq!(cart.cpu_read(0x8000), 14);
    // CHR RAM 可写
    cart.ppu_write(0x0123, 0x5A);
    assert_eq!(cart.ppu_read(0x0123), 0x5A);
}

#[test]
fn cnrom_mapping() {
    // 16KB CHR = 2 个 8KB 银行
    let mut cart = cart_with(2, 4, 3, 0);
    assert_eq!(cart.ppu_read(0x0000), 0);
    cart.cpu_write(0x8000, 1);
    // CHR 银行 1 位于偏移 8KB，即 4KB 分块的块 2、3
    assert_eq!(cart.ppu_read(0x0000), 2);
    assert_eq!(cart.ppu_read(0x1FFF), 3);
    // PRG 仍按 NROM 映射
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 0);
}

#[test]
fn axrom_mapping() {
    // 128KB = 4 个 32KB 银行
    let mut cart = cart_with(16, 2, 7, 0);
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);
    cart.cpu_write(0x8000, 0x12); // bit4=1 -> 单屏上半，bank 2
    assert_eq!(cart.cpu_read(0x8000), 8);
    assert_eq!(cart.cpu_read(0xC000), 10);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen1);
    cart.cpu_write(0x8000, 0x01);
    assert_eq!(cart.cpu_read(0x8000), 4);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);
}

#[test]
fn mmc1_banking_and_mirroring() {
    // 128KB PRG（16 个 8KB 块）、32KB CHR（8 个 4KB 块）
    let mut cart = cart_with(16, 8, 1, 0);
    // 上电 control = 0x0C：单屏低端镜像、PRG 模式 3、CHR 8KB 模式
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);

    // PRG 寄存器（$E000-$FFFF）= 3 -> $8000 映射 16KB 银行 3（8KB 块 6、7）
    mmc1_write(&mut cart, 0xE000, 3);
    assert_eq!(cart.cpu_read(0x8000), 6);
    assert_eq!(cart.cpu_read(0xBFFF), 7);
    assert_eq!(cart.cpu_read(0xC000), 14);

    // PRG 模式 0（32KB 切换，忽略最低位）：control = 0x00
    mmc1_write(&mut cart, 0x8000, 0x00);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);
    mmc1_write(&mut cart, 0xE000, 4);
    assert_eq!(cart.cpu_read(0x8000), 8);
    assert_eq!(cart.cpu_read(0xC000), 10);

    // PRG 模式 2（$C000 可切换，$8000 固定第 0 银行）+ 垂直镜像：control = 0x0A
    mmc1_write(&mut cart, 0x8000, 0x0A);
    assert_eq!(cart.mirroring(), Mirroring::Vertical);
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 8);

    // 切回 PRG 模式 3 + 8KB CHR 模式：control = 0x0C
    mmc1_write(&mut cart, 0x8000, 0x0C);
    assert_eq!(cart.cpu_read(0x8000), 8);
    assert_eq!(cart.cpu_read(0xC000), 14);
    mmc1_write(&mut cart, 0xA000, 2); // chr0 = 2 -> 8KB 银行 1（4KB 块 2、3）
    assert_eq!(cart.ppu_read(0x0000), 2);
    assert_eq!(cart.ppu_read(0x1000), 3);

    // 4KB CHR 模式：control = 0x1C
    mmc1_write(&mut cart, 0x8000, 0x1C);
    mmc1_write(&mut cart, 0xA000, 5); // chr0 = 5 -> $0000-$0FFF
    mmc1_write(&mut cart, 0xC000, 6); // chr1 = 6 -> $1000-$1FFF
    assert_eq!(cart.ppu_read(0x0000), 5);
    assert_eq!(cart.ppu_read(0x0FFF), 5);
    assert_eq!(cart.ppu_read(0x1000), 6);

    // 单屏镜像模式
    mmc1_write(&mut cart, 0x8000, 0x1D); // 保留 chr 模式 1，镜像 = 单屏高端
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen1);
    mmc1_write(&mut cart, 0x8000, 0x1C);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);

    // bit7 置位复位移位寄存器并锁定 PRG 模式 3（镜像位保持）
    cart.cpu_write(0x8000, 0x80);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);
    // 复位后仅写 4 位不应改变寄存器（此时 prg 寄存器为 4 -> $8000 块 8）
    for i in 0..4 {
        cart.cpu_write(0xE000, (2u8 >> i) & 1);
    }
    assert_eq!(cart.cpu_read(0x8000), 8, "未凑满 5 位时 PRG 寄存器不应更新");
    // 写入第 5 位后寄存器更新为 2 -> 16KB 银行 2 -> 8KB 块 4
    cart.cpu_write(0xE000, 1);
    assert_eq!(cart.cpu_read(0x8000), 4);
}

#[test]
fn mmc3_banking_chr_and_irq() {
    // 128KB PRG（16 个 8KB 块）、64KB CHR（64 个 1KB 块，值为块号）
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(64), 4, 0)).unwrap();

    // 复位后：$8000=R6=0，$A000=R7=0，$C000=倒数第二，$E000=最后
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xA000), 0);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // PRG 模式 0：R6 控制 $8000，R7 控制 $A000
    cart.cpu_write(0x8000, 6);
    cart.cpu_write(0x8001, 3);
    cart.cpu_write(0x8000, 7);
    cart.cpu_write(0x8001, 5);
    assert_eq!(cart.cpu_read(0x8000), 3);
    assert_eq!(cart.cpu_read(0xA000), 5);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // PRG 模式 1（bank_select bit6）：$8000 固定倒数第二，$C000 由 R6 控制
    cart.cpu_write(0x8000, 0x40 | 6);
    cart.cpu_write(0x8001, 1);
    assert_eq!(cart.cpu_read(0x8000), 14);
    assert_eq!(cart.cpu_read(0xA000), 5);
    assert_eq!(cart.cpu_read(0xC000), 1);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // CHR 模式 0：R0/R1 为 2KB（忽略最低位），R2..R5 为 1KB
    cart.cpu_write(0x8000, 0);
    cart.cpu_write(0x8001, 4); // R0 = 4 -> 2KB 银行 2
    cart.cpu_write(0x8000, 1);
    cart.cpu_write(0x8001, 7); // R1 = 6 -> 2KB 银行 3
    for (reg, bank) in [(2u8, 9u8), (3, 10), (4, 11), (5, 12)] {
        cart.cpu_write(0x8000, reg);
        cart.cpu_write(0x8001, bank);
    }
    assert_eq!(cart.ppu_read(0x0000), 4);
    assert_eq!(cart.ppu_read(0x0400), 5);
    assert_eq!(cart.ppu_read(0x0800), 6);
    assert_eq!(cart.ppu_read(0x0C00), 7);
    assert_eq!(cart.ppu_read(0x1000), 9);
    assert_eq!(cart.ppu_read(0x1400), 10);
    assert_eq!(cart.ppu_read(0x1800), 11);
    assert_eq!(cart.ppu_read(0x1C00), 12);

    // CHR 模式 1（bank_select bit7）：R0/R1 去 $1000/$1800，R2..R5 在低 4KB
    cart.cpu_write(0x8000, 0x80 | 2);
    assert_eq!(cart.ppu_read(0x0000), 9);
    assert_eq!(cart.ppu_read(0x1000), 4);
    assert_eq!(cart.ppu_read(0x1400), 5);
    assert_eq!(cart.ppu_read(0x1800), 6);
    assert_eq!(cart.ppu_read(0x1C00), 7);

    // 镜像控制
    cart.cpu_write(0xA000, 0);
    assert_eq!(cart.mirroring(), Mirroring::Vertical);
    cart.cpu_write(0xA000, 1);
    assert_eq!(cart.mirroring(), Mirroring::Horizontal);

    // IRQ：latch=2，reload，使能；第 1 次时钟重载，第 2、3 次递减到 0 触发
    cart.cpu_write(0xC000, 2);
    cart.cpu_write(0xC001, 0);
    cart.cpu_write(0xE001, 0);
    assert!(!cart.irq_line());
    cart.scanline_clock();
    assert!(!cart.irq_line());
    cart.scanline_clock();
    assert!(!cart.irq_line(), "latch=2 时应在第 3 次扫描线时钟触发");
    cart.scanline_clock();
    assert!(cart.irq_line());
    // 写 $E000 关闭并清除 IRQ
    cart.cpu_write(0xE000, 0);
    assert!(!cart.irq_line());
    // disable 状态下时钟不再触发
    cart.scanline_clock();
    cart.scanline_clock();
    cart.scanline_clock();
    assert!(!cart.irq_line());
}

#[test]
fn jaleco140_banking_and_mirroring() {
    // 64KB PRG（2 个 32KB 银行，8 个 8KB 块）、32KB CHR（4 个 8KB 银行）；mapper 140
    let mut cart = cart_with(8, 8, 140, 1); // flags6=1 -> 垂直镜像
    assert_eq!(cart.mirroring(), Mirroring::Vertical);
    // 复位后寄存器为 0：32KB 银行 0（块 0..3），CHR 8KB 银行 0（4KB 块 0..1）
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xA000), 1);
    assert_eq!(cart.cpu_read(0xC000), 2);
    assert_eq!(cart.cpu_read(0xE000), 3);
    assert_eq!(cart.ppu_read(0x0000), 0);
    assert_eq!(cart.ppu_read(0x1FFF), 1);

    // $6000 写 0x13：P=(val>>4)&3=1（32KB 银行 1 -> 块 4..7），C=val&0xF=3（8KB 银行 3 -> 块 6..7）
    cart.cpu_write(0x6000, 0x13);
    assert_eq!(cart.cpu_read(0x8000), 4);
    assert_eq!(cart.cpu_read(0xC000), 6);
    assert_eq!(cart.ppu_read(0x0000), 6);
    assert_eq!(cart.ppu_read(0x1FFF), 7);

    // $7FFF 写 0x02：P=0，C=2（8KB 银行 2 -> 块 4..5）
    cart.cpu_write(0x7FFF, 0x02);
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xC000), 2);
    assert_eq!(cart.ppu_read(0x0000), 4);
    assert_eq!(cart.ppu_read(0x1FFF), 5);

    // 越界 CHR 银行按 8KB 银行数回绕：C=5 -> 5 % 4 = 1（块 2..3）
    cart.cpu_write(0x6000, 0x05);
    assert_eq!(cart.ppu_read(0x0000), 2);
    assert_eq!(cart.ppu_read(0x1FFF), 3);

    // JF-11/14 无 PRG RAM：$6000-$7FFF 读回 0，写寄存器不会污染 PRG RAM
    assert_eq!(cart.cpu_read(0x6000), 0);
    assert_eq!(cart.cpu_read(0x7FFF), 0);
    assert!(cart.prg_ram.iter().all(|&b| b == 0));
    // 即使头里带电池标志，也视为无电池存档
    let mut bat = cart_with(8, 8, 140, 0x02);
    assert!(bat.battery);
    assert!(!bat.has_battery());
    bat.cpu_write(0x6000, 0x99);
    assert!(bat.prg_ram.iter().all(|&b| b == 0));
    // 镜像固定来自 iNES 头
    assert_eq!(bat.mirroring(), Mirroring::Horizontal);
    bat.cpu_write(0x9000, 0x01);
    assert_eq!(bat.mirroring(), Mirroring::Horizontal);
}

#[test]
fn vrc_mapper25_banking_mirroring_and_irq() {
    // 128KB PRG（16 个 8KB 块）、64KB CHR（64 个 1KB 块，值为块号）；mapper 25
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(64), 25, 0)).unwrap();

    // 复位：$8000=b0(0)、$A000=b1(1)、$C000=倒数第二(14)、$E000=最后(15)；
    // CHR 8 个 1KB 槽依次为银行 0..7；镜像取自头（flags6=0 -> 水平）
    assert_eq!(cart.mirroring(), Mirroring::Horizontal);
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xA000), 1);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.cpu_read(0xE000), 15);
    for i in 0..8u16 {
        assert_eq!(cart.ppu_read(i * 0x400), i as u8, "CHR 1KB 槽 {i}");
    }

    // PRG 银行切换
    cart.cpu_write(0x8000, 3);
    cart.cpu_write(0xA000, 5);
    assert_eq!(cart.cpu_read(0x8000), 3);
    assert_eq!(cart.cpu_read(0xA000), 5);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // $9001（Combined 译码归一化后 pos=2）：bit1 = PRG swap，bit0 = PRG RAM 使能
    assert_eq!(cart.cpu_read(0x6000), 0, "默认 PRG RAM 未使能");
    cart.cpu_write(0x6000, 0x55);
    assert_eq!(cart.cpu_read(0x6000), 0, "未使能时写入应忽略");
    cart.cpu_write(0x9001, 0x03);
    assert_eq!(cart.cpu_read(0x8000), 14, "swap 后 $8000 固定倒数第二");
    assert_eq!(cart.cpu_read(0xC000), 3, "swap 后 $C000 由 b0 控制");
    cart.cpu_write(0x6000, 0xAB);
    assert_eq!(cart.cpu_read(0x6000), 0xAB, "PRG RAM 使能后应可读写");
    cart.cpu_write(0x9001, 0x02); // 关闭 PRG RAM，保留 swap
    assert_eq!(cart.cpu_read(0x6000), 0, "关闭后读回 0");
    cart.cpu_write(0x6000, 0x77);
    cart.cpu_write(0x9001, 0x03);
    assert_eq!(cart.cpu_read(0x6000), 0xAB, "关闭期间写入不应生效");
    cart.cpu_write(0x9001, 0x00); // 关闭 swap 与 RAM
    assert_eq!(cart.cpu_read(0x8000), 3);
    assert_eq!(cart.cpu_read(0xC000), 14);

    // 镜像：$9000 / $9002（pos 0 / 1）写 2 位镜像模式
    cart.cpu_write(0x9000, 0);
    assert_eq!(cart.mirroring(), Mirroring::Vertical);
    cart.cpu_write(0x9002, 1);
    assert_eq!(cart.mirroring(), Mirroring::Horizontal);
    cart.cpu_write(0x9000, 2);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen0);
    cart.cpu_write(0x9000, 3);
    assert_eq!(cart.mirroring(), Mirroring::SingleScreen1);

    // CHR 银行 0（1KB 槽 0）：$B000 写低 4 位，$B002 写高 5 位
    cart.cpu_write(0xB000, 0x03);
    cart.cpu_write(0xB002, 0x01);
    assert_eq!(cart.ppu_read(0x0000), 0x13);
    // 仅改高半字节应保留低半字节
    cart.cpu_write(0xB002, 0x02);
    assert_eq!(cart.ppu_read(0x0000), 0x23);
    // CHR 银行 1（1KB 槽 1）：$B001 低、$B003 高
    cart.cpu_write(0xB001, 0x05);
    cart.cpu_write(0xB003, 0x02);
    assert_eq!(cart.ppu_read(0x0400), 0x25);
    // $D000 页的 base=4：写槽 4 的低/高半字节
    cart.cpu_write(0xD000, 0x07);
    cart.cpu_write(0xD002, 0x01);
    assert_eq!(cart.ppu_read(0x1000), 0x17);

    // IRQ：$F000 低半字节 + $F008 高半字节组成 8 位锁存值
    cart.cpu_write(0xF000, 0x02);
    cart.cpu_write(0xF008, 0x00);
    // $F001 控制：bit0=确认后使能，bit1=当前使能，bit2=周期模式
    cart.cpu_write(0xF001, 0x06); // 使能 + 周期模式，counter = latch = 2
    assert!(!cart.irq_line());
    for _ in 0..253 {
        cart.clock_cpu();
    }
    assert!(!cart.irq_line(), "counter 应从 2 递增到 0xFF 之前不触发");
    cart.clock_cpu();
    assert!(cart.irq_line(), "counter 到 0xFF 后下一次时钟回绕并触发 IRQ");

    // 控制值 0x06 的“确认后使能”位为 0：$F003 确认后清除 pending 并关闭 IRQ
    cart.cpu_write(0xF003, 0x00);
    assert!(!cart.irq_line());
    for _ in 0..300 {
        cart.clock_cpu();
    }
    assert!(!cart.irq_line(), "关闭后周期时钟不应再触发");

    // 扫描线模式（每 341/3 ≈ 114 个 CPU 周期计数一次），bit0=1 表示确认后保持使能
    cart.cpu_write(0xF000, 0x00);
    cart.cpu_write(0xF008, 0x00);
    cart.cpu_write(0xF001, 0x03); // 使能 + 确认后保持，扫描线模式，latch = 0
    for _ in 0..100 {
        cart.clock_cpu();
    }
    assert!(!cart.irq_line(), "扫描线模式计数较慢，100 个周期不应触发");
    for _ in 0..30_000 {
        cart.clock_cpu();
    }
    assert!(cart.irq_line(), "扫描线模式应在约 114*256 个周期后触发");
    // 确认后清除 pending，但因 bit0=1 保持使能，下一轮仍会触发
    cart.cpu_write(0xF003, 0x00);
    assert!(!cart.irq_line());
    for _ in 0..30_000 {
        cart.clock_cpu();
    }
    assert!(cart.irq_line(), "确认后保持使能，下一轮应再次触发");
}

#[test]
fn tqrom_chr_rom_and_ram_switching() {
    // 128KB PRG（16 个 8KB 块）、32KB CHR ROM（32 个 1KB 块，值为块号）；mapper 119
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(32), 119, 0)).unwrap();

    // PRG 与 MMC3 相同：R6/R7 控制 $8000/$A000，$C000 固定倒数第二，$E000 固定最后
    cart.cpu_write(0x8000, 6);
    cart.cpu_write(0x8001, 3);
    assert_eq!(cart.cpu_read(0x8000), 3);
    assert_eq!(cart.cpu_read(0xC000), 14);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // CHR ROM：R0 是 2KB 寄存器（bit0 忽略），R2 是 1KB 寄存器
    cart.cpu_write(0x8000, 0);
    cart.cpu_write(0x8001, 6);
    assert_eq!(cart.ppu_read(0x0000), 6);
    assert_eq!(cart.ppu_read(0x03FF), 6);
    assert_eq!(cart.ppu_read(0x0400), 7);
    cart.cpu_write(0x8000, 2);
    cart.cpu_write(0x8001, 8);
    assert_eq!(cart.ppu_read(0x1000), 8);
    // CHR ROM 写入应被忽略
    cart.ppu_write(0x0000, 0x99);
    assert_eq!(cart.ppu_read(0x0000), 6);

    // R2 写 bit6=1 -> 切换到 8KB CHR RAM，低 3 位作为 1KB 银行号
    cart.cpu_write(0x8001, 0x43); // RAM 银行 3
    assert_eq!(cart.ppu_read(0x1000), 0, "CHR RAM 初始为 0");
    cart.ppu_write(0x1000, 0x5A);
    cart.ppu_write(0x13FF, 0xA5);
    assert_eq!(cart.ppu_read(0x1000), 0x5A);
    assert_eq!(cart.ppu_read(0x13FF), 0xA5);
    // 切到 RAM 银行 0，互不影响
    cart.cpu_write(0x8001, 0x40);
    assert_eq!(cart.ppu_read(0x1000), 0);
    cart.ppu_write(0x1000, 0x77);
    assert_eq!(cart.ppu_read(0x1000), 0x77);
    // 切回 RAM 银行 3 仍保留原内容
    cart.cpu_write(0x8001, 0x43);
    assert_eq!(cart.ppu_read(0x1000), 0x5A);
    assert_eq!(cart.ppu_read(0x13FF), 0xA5);
    // 2KB 寄存器 R0 选择 CHR RAM：0x42 -> 原始值 0x42（bit0 被屏蔽）-> RAM 银行 2
    cart.cpu_write(0x8000, 0);
    cart.cpu_write(0x8001, 0x42);
    cart.ppu_write(0x0000, 0x3C);
    assert_eq!(cart.ppu_read(0x0000), 0x3C);
    // 2KB 寄存器的高半区应映射到相邻的 RAM 银行 3（即前面用 R2=0x43 写过的物理银行），
    // 而不是与低半区（银行 2）重复
    assert_eq!(cart.ppu_read(0x0400), 0x5A, "高半区对应 RAM 银行 3 的原有内容");
    cart.ppu_write(0x0400, 0x6E);
    assert_eq!(cart.ppu_read(0x0400), 0x6E);
    assert_eq!(cart.ppu_read(0x0000), 0x3C, "高低两个 1KB 半区互不影响");
}

#[test]
fn mmc5_prg_chr_extattr_and_registers() {
    // 128KB PRG（16 个 8KB 块）、64KB CHR（64 个 1KB 块，值为块号）；mapper 5，水平镜像
    let mut cart = Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(64), 5, 0)).unwrap();

    // 上电 PRG 模式 3：$8000/$A000/$C000 -> 块 0，$E000 -> 最后一块 15
    assert_eq!(cart.cpu_read(0x8000), 0);
    assert_eq!(cart.cpu_read(0xA000), 0);
    assert_eq!(cart.cpu_read(0xC000), 0);
    assert_eq!(cart.cpu_read(0xE000), 15);

    // 模式 3：四个 8KB 窗口分别由 $5114-$5117 选择；
    // $8000-$DFFF 的寄存器 bit7=1 才选择 PRG ROM（bit7=0 时为 PRG RAM，见下）
    cart.cpu_write(0x5100, 3);
    cart.cpu_write(0x5114, 0x82); // ROM 块 2
    cart.cpu_write(0x5115, 0x84); // ROM 块 4
    cart.cpu_write(0x5116, 0x86); // ROM 块 6
    cart.cpu_write(0x5117, 8); // $E000 恒为 ROM：块 8
    assert_eq!(cart.cpu_read(0x8000), 2);
    assert_eq!(cart.cpu_read(0xA000), 4);
    assert_eq!(cart.cpu_read(0xC000), 6);
    assert_eq!(cart.cpu_read(0xE000), 8);

    // 模式 0：32KB 由 $5117 选择并对齐到 4 个 8KB 块（5 & !3 = 4）
    cart.cpu_write(0x5100, 0);
    cart.cpu_write(0x5117, 5);
    assert_eq!(cart.cpu_read(0x8000), 4);
    assert_eq!(cart.cpu_read(0xA000), 5);
    assert_eq!(cart.cpu_read(0xC000), 6);
    assert_eq!(cart.cpu_read(0xE000), 7);

    // 模式 1：$8000/$A000 由 $5115 选 16KB（bit7=1 为 ROM），$C000/$E000 由 $5117 选 16KB
    cart.cpu_write(0x5100, 1);
    cart.cpu_write(0x5115, 0x86); // ROM 银行 (6 & !1) = 6 -> 块 6、7
    cart.cpu_write(0x5117, 9); // ROM 银行 (9 & !1) = 8 -> 块 8、9
    assert_eq!(cart.cpu_read(0x8000), 6);
    assert_eq!(cart.cpu_read(0xA000), 7);
    assert_eq!(cart.cpu_read(0xC000), 8);
    assert_eq!(cart.cpu_read(0xE000), 9);

    // PRG RAM：64KB，由 $5113 选 $6000 窗口的 8KB 银行；默认写保护打开（$5102=2、$5103=1）
    assert_eq!(cart.prg_ram.len(), 64 * 1024);
    cart.cpu_write(0x5113, 2);
    cart.cpu_write(0x6000, 0xAB);
    assert_eq!(cart.cpu_read(0x6000), 0xAB);
    cart.cpu_write(0x5113, 3);
    assert_eq!(cart.cpu_read(0x6000), 0, "不同 PRG RAM 银行应相互隔离");
    cart.cpu_write(0x5102, 0); // 关闭写保护
    cart.cpu_write(0x5113, 2);
    cart.cpu_write(0x6000, 0xCD);
    assert_eq!(cart.cpu_read(0x6000), 0xAB, "写保护期间写入应被忽略");
    cart.cpu_write(0x5102, 2);
    cart.cpu_write(0x5103, 1);
    cart.cpu_write(0x6000, 0xCD);
    assert_eq!(cart.cpu_read(0x6000), 0xCD, "恢复写保护条件后应可写");

    // 模式 1 且 $5115 bit7=0：$8000/$A000 映射到 PRG RAM 银行（银行号 + 窗口号）
    cart.cpu_write(0x5113, 2);
    cart.cpu_write(0x6000, 0xAB); // PRG RAM 银行 2，偏移 0
    cart.cpu_write(0x5100, 1);
    cart.cpu_write(0x5115, 0x02); // RAM 银行 2
    assert_eq!(cart.cpu_read(0x8000), 0xAB);
    cart.cpu_write(0x8000, 0x77);
    assert_eq!(cart.cpu_read(0x8000), 0x77);
    assert_eq!(cart.cpu_read(0x6000), 0x77, "同一块 PRG RAM");

    // CHR 模式 0：8KB 由 A 组 chr_a[7] 决定
    cart.cpu_write(0x5101, 0);
    cart.cpu_write(0x5127, 3); // 8KB 银行 3 -> 1KB 块 24..31
    assert_eq!(cart.ppu_read(0x0000), 24);
    assert_eq!(cart.ppu_read(0x1FFF), 31);
    assert_eq!(cart.ppu_read_bg(0x0000, false, None), 24);

    // CHR 模式 1（4KB）：$0000 用 chr_a[3]，$1000 用 chr_a[7]
    cart.cpu_write(0x5101, 1);
    cart.cpu_write(0x5123, 2); // 4KB 银行 2 -> 块 8..11
    cart.cpu_write(0x5127, 3); // 4KB 银行 3 -> 块 12..15
    assert_eq!(cart.ppu_read(0x0000), 8);
    assert_eq!(cart.ppu_read(0x0FFF), 11);
    assert_eq!(cart.ppu_read(0x1000), 12);
    assert_eq!(cart.ppu_read(0x1FFF), 15);

    // CHR 模式 3（1KB）：8 个槽用 chr_a[slot]
    cart.cpu_write(0x5101, 3);
    cart.cpu_write(0x5120, 1);
    cart.cpu_write(0x5121, 2);
    cart.cpu_write(0x5122, 5);
    assert_eq!(cart.ppu_read(0x0000), 1);
    assert_eq!(cart.ppu_read(0x0400), 2);
    assert_eq!(cart.ppu_read(0x0800), 5);

    // 8×16 精灵模式下背景使用 B 组 chr_b[3]（$512B），精灵始终用 A 组
    cart.cpu_write(0x5101, 0);
    cart.cpu_write(0x512B, 4); // 8KB 银行 4 -> 块 32..39
    assert_eq!(cart.ppu_read_bg(0x0000, false, None), 24);
    assert_eq!(cart.ppu_read_bg(0x0000, true, None), 32);
    assert_eq!(cart.ppu_read_sprite(0x0000, true), 24);

    // ExRAM：模式 0/1 可写，但仅模式 2/3 可直接读
    cart.cpu_write(0x5104, 1);
    cart.cpu_write(0x5C05, 0x45);
    assert_eq!(cart.cpu_read(0x5C05), 0, "模式 1 下 ExRAM 不可直接读");
    assert_eq!(cart.mmc5_ext_attr(5), Some(0x45));
    assert_eq!(cart.mmc5_ext_attr(0x400 | 5), Some(0x45));

    // 扩展属性模式：背景固定 4KB 银行 = (($5130 & 3) << 6) | (attr & 0x3F)
    // 0x45 & 0x3F = 5 -> 4KB 银行 5 -> 1KB 块 20..23
    assert_eq!(cart.ppu_read_bg(0x0000, false, Some(0x45)), 20);
    assert_eq!(cart.ppu_read_bg(0x1FFF, false, Some(0x45)), 23);
    cart.cpu_write(0x5130, 1);
    match &cart.mapper {
        Mapper::Mmc5(m) => {
            assert_eq!(m.chr_bank(0x0000, false, false, Some(0x45)), ((1 << 6) | 5, 0x1000));
        }
        _ => panic!("应为 MMC5 mapper"),
    }

    // 名称表映射 $5105：每 2 位控制一个象限（0=CIRAM 页 0，1=CIRAM 页 1，2=ExRAM，3=Fill）
    let mut vram = vec![0u8; 2048];
    cart.cpu_write(0x5104, 0);
    cart.cpu_write(0x5105, 0x50); // 水平：象限 0/1 -> 页 0，象限 2/3 -> 页 1
    cart.nt_write(0x2000, 0x11, &mut vram);
    cart.nt_write(0x2C00, 0x22, &mut vram); // 象限 3 -> CIRAM 页 1
    assert_eq!(vram[0x000], 0x11);
    assert_eq!(vram[0x400], 0x22);
    assert_eq!(cart.nt_read(0x2000, &vram), 0x11);
    assert_eq!(cart.nt_read(0x2C00, &vram), 0x22);

    // ExRAM 作名称表（象限选择 2）：模式 0/1 直接读写 ExRAM
    cart.cpu_write(0x5105, 0xAA);
    cart.nt_write(0x2000, 0x33, &mut vram);
    assert_eq!(cart.nt_read(0x2000, &vram), 0x33);
    // 模式 2 下选择 2 的名称表读回 0
    cart.cpu_write(0x5104, 2);
    assert_eq!(cart.nt_read(0x2000, &vram), 0);
    cart.cpu_write(0x5104, 0);

    // Fill 模式（象限选择 3）：$5106 图块号，$5107 属性色（复制到 4 个象限）
    cart.cpu_write(0x5105, 0xFF);
    cart.cpu_write(0x5106, 0x5A);
    cart.cpu_write(0x5107, 0x02);
    assert_eq!(cart.nt_read(0x2000, &vram), 0x5A);
    assert_eq!(cart.nt_read(0x23BF, &vram), 0x5A);
    assert_eq!(cart.nt_read(0x23C0, &vram), 0xAA);

    // ExRAM 模式 2 可读写；模式 3 只读不可写
    cart.cpu_write(0x5104, 2);
    cart.cpu_write(0x5C10, 0x66);
    assert_eq!(cart.cpu_read(0x5C10), 0x66);
    cart.cpu_write(0x5104, 3);
    cart.cpu_write(0x5C10, 0x99);
    assert_eq!(cart.cpu_read(0x5C10), 0x66, "模式 3 下 ExRAM 不可写");

    // 硬件乘法器：8×8 -> 16 位，$5205 低字节、$5206 高字节
    cart.cpu_write(0x5205, 13);
    cart.cpu_write(0x5206, 17);
    assert_eq!(cart.cpu_read(0x5205), 221);
    assert_eq!(cart.cpu_read(0x5206), 0);
    cart.cpu_write(0x5205, 20);
    cart.cpu_write(0x5206, 20);
    assert_eq!(cart.cpu_read(0x5205), 0x90);
    assert_eq!(cart.cpu_read(0x5206), 0x01);

    // 扫描线 IRQ：$5203 比较值，$5204 bit7 使能；读 $5204 返回状态并清除 pending
    cart.cpu_write(0x5203, 10);
    cart.cpu_write(0x5204, 0x80);
    for line in 0..10u16 {
        cart.scanline_clock_at(line, true);
    }
    assert!(!cart.irq_line(), "未到比较行不应触发");
    cart.scanline_clock_at(10, true);
    assert!(cart.irq_line());
    let status = cart.cpu_read(0x5204);
    assert_eq!(status & 0x80, 0x80, "IRQ pending 标志");
    assert_eq!(status & 0x40, 0x40, "in-frame 标志");
    assert!(!cart.irq_line(), "读 $5204 后应清除 pending");
    cart.scanline_clock_at(11, true);
    assert!(!cart.irq_line());
    // 关闭使能会清除 pending 且不再触发
    cart.scanline_clock_at(10, true);
    assert!(cart.irq_line());
    cart.cpu_write(0x5204, 0x00);
    assert!(!cart.irq_line());
    cart.scanline_clock_at(10, true);
    assert!(!cart.irq_line());
}

#[test]
fn new_mappers_state_roundtrip() {
    // Mapper 140：恢复 PRG/CHR 银行
    let mut c140 = cart_with(8, 8, 140, 0);
    c140.cpu_write(0x6000, 0x12); // P=1, C=2
    let mut w = StateWriter::new();
    c140.save_state(&mut w);
    let data140 = w.into_inner();
    let mut r140 = cart_with(8, 8, 140, 0);
    r140.load_state(&mut StateReader::new(&data140)).unwrap();
    assert_eq!(r140.cpu_read(0x8000), 4);
    assert_eq!(r140.ppu_read(0x0000), 4);

    // Mapper 25 VRC：恢复 PRG/CHR 银行、镜像、PRG RAM 使能与 IRQ 计数
    let make25 = || Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(64), 25, 0)).unwrap();
    let mut c25 = make25();
    c25.cpu_write(0x8000, 3);
    c25.cpu_write(0x9000, 2);
    c25.cpu_write(0x9001, 0x01);
    c25.cpu_write(0x6000, 0x42);
    c25.cpu_write(0xB000, 0x02);
    c25.cpu_write(0xB002, 0x01); // CHR 银行 0 = 0x12
    c25.cpu_write(0xF000, 0x04);
    c25.cpu_write(0xF001, 0x06); // 使能 + 周期模式，counter = latch = 4
    for _ in 0..20 {
        c25.clock_cpu();
    }
    let mut w = StateWriter::new();
    c25.save_state(&mut w);
    let data25 = w.into_inner();
    let mut r25 = make25();
    r25.load_state(&mut StateReader::new(&data25)).unwrap();
    assert_eq!(r25.cpu_read(0x8000), 3);
    assert_eq!(r25.cpu_read(0x6000), 0x42);
    assert_eq!(r25.mirroring(), Mirroring::SingleScreen0);
    assert_eq!(r25.ppu_read(0x0000), 0x12);
    assert!(!r25.irq_line());
    for _ in 0..(256 - 4 - 20) {
        r25.clock_cpu();
    }
    assert!(r25.irq_line(), "IRQ 计数应从中断点继续并触发");

    // Mapper 119 TQROM：恢复 MMC3 寄存器与 CHR RAM 内容
    let make119 = || Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(32), 119, 0)).unwrap();
    let mut c119 = make119();
    c119.cpu_write(0x8000, 2);
    c119.cpu_write(0x8001, 0x43); // CHR RAM 银行 3
    c119.ppu_write(0x1000, 0x5A);
    c119.cpu_write(0x8000, 6);
    c119.cpu_write(0x8001, 5);
    let mut w = StateWriter::new();
    c119.save_state(&mut w);
    let data119 = w.into_inner();
    let mut r119 = make119();
    r119.load_state(&mut StateReader::new(&data119)).unwrap();
    assert_eq!(r119.cpu_read(0x8000), 5);
    assert_eq!(r119.ppu_read(0x1000), 0x5A, "TQROM CHR RAM 内容应恢复");

    // Mapper 5 MMC5：恢复 PRG/CHR 寄存器、PRG RAM、ExRAM
    let make5 = || Cart::from_ines(&make_ines(&prg_with_blocks(16), &chr_by_1k(64), 5, 0)).unwrap();
    let mut c5 = make5();
    c5.cpu_write(0x5100, 3);
    c5.cpu_write(0x5114, 0x85); // bit7=1 选择 ROM 块 5
    c5.cpu_write(0x5113, 1);
    c5.cpu_write(0x6000, 0xBE);
    c5.cpu_write(0x5104, 2);
    c5.cpu_write(0x5C00, 0xEF);
    c5.cpu_write(0x5101, 3);
    c5.cpu_write(0x5120, 9);
    let mut w = StateWriter::new();
    c5.save_state(&mut w);
    let data5 = w.into_inner();
    let mut r5 = make5();
    r5.load_state(&mut StateReader::new(&data5)).unwrap();
    assert_eq!(r5.cpu_read(0x8000), 5);
    assert_eq!(r5.cpu_read(0x6000), 0xBE);
    assert_eq!(r5.cpu_read(0x5C00), 0xEF);
    assert_eq!(r5.ppu_read(0x0000), 9);
}

#[test]
fn cart_state_roundtrip() {
    // 带 CHR RAM 与电池的 UxROM 卡带
    let mut cart = cart_with(8, 0, 2, 0x02);
    assert!(cart.chr_is_ram);
    cart.cpu_write(0x8000, 2);
    cart.cpu_write(0x6000, 0xAB);
    cart.cpu_write(0x7FFF, 0xCD);
    cart.ppu_write(0x1234, 0x77);

    let mut w = StateWriter::new();
    cart.save_state(&mut w);
    let data = w.into_inner();

    let mut restored = cart_with(8, 0, 2, 0x02);
    let mut r = StateReader::new(&data);
    restored.load_state(&mut r).unwrap();
    assert_eq!(restored.cpu_read(0x8000), 4, "mapper 银行寄存器应恢复");
    assert_eq!(restored.cpu_read(0x6000), 0xAB);
    assert_eq!(restored.cpu_read(0x7FFF), 0xCD);
    assert_eq!(restored.ppu_read(0x1234), 0x77);

    // 不匹配的 mapper 应报错
    let mut wrong = cart_with(8, 0, 0, 0);
    let mut r = StateReader::new(&data);
    assert!(matches!(wrong.load_state(&mut r), Err(CoreError::InvalidState(_))));
}

#[test]
fn prg_hash_is_stable_and_discriminating() {
    let a = vec![0x12u8; 128];
    let mut b = a.clone();
    b[10] = 0x13;
    assert_eq!(prg_hash(&a), prg_hash(&a), "同一数据 hash 必须稳定");
    assert_ne!(prg_hash(&a), prg_hash(&b), "不同数据 hash 必须不同");
}

#[test]
fn byte_patch_applies_only_when_all_from_bytes_match() {
    let bytes = [
        BytePatch { offset: 2, from: 0xAA, to: 0xEA },
        BytePatch { offset: 5, from: 0xBB, to: 0xEA },
    ];
    // 全部匹配：应用
    let mut ok = vec![0u8; 8];
    ok[2] = 0xAA;
    ok[5] = 0xBB;
    assert!(apply_bytes(&mut ok, &bytes));
    assert_eq!(ok[2], 0xEA);
    assert_eq!(ok[5], 0xEA);

    // 有一个不匹配：整体不写入
    let mut bad = vec![0u8; 8];
    bad[2] = 0xAA;
    bad[5] = 0x00;
    assert!(!apply_bytes(&mut bad, &bytes));
    assert_eq!(bad[2], 0xAA, "失败时不得部分写入");

    // 越界：不应用
    let mut short = vec![0u8; 3];
    short[2] = 0xAA;
    assert!(!apply_bytes(&mut short, &bytes));
}

#[test]
fn rom_patch_does_not_touch_unknown_prg() {
    // 非目标 ROM（hash 不匹配）不应被修改
    let mut prg = vec![0x5Au8; 4096];
    let before = prg.clone();
    assert!(apply(&mut prg).is_none());
    assert_eq!(prg, before);
}
