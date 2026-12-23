//! APU 单元测试：声道发声、帧计数器 IRQ、DMC 取样与状态往返。

use corememo_core::{StateReader, StateWriter};
use corememo_fc::apu::{Apu, SAMPLE_RATE};

fn clock(apu: &mut Apu, cycles: usize) {
    for _ in 0..cycles {
        apu.clock_cpu();
    }
}

fn drain(apu: &mut Apu) -> Vec<i16> {
    let mut out = Vec::new();
    apu.drain_audio(&mut out);
    out
}

fn peak(samples: &[i16]) -> i32 {
    samples.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0)
}

#[test]
fn sample_rate_constant() {
    assert_eq!(SAMPLE_RATE, 48_000);
}

#[test]
fn pulse_channel_produces_audible_output() {
    let mut apu = Apu::new();
    // 启用 pulse1；duty=2，halt，constant volume=15 -> $4000 = 0xBF
    apu.write_register(0x4015, 0x01);
    apu.write_register(0x4000, 0xBF);
    apu.write_register(0x4001, 0x00);
    apu.write_register(0x4002, 0x40); // period low
    apu.write_register(0x4003, 0x08); // period high 0，length 表索引 1 -> 254

    clock(&mut apu, 4000);
    let out = drain(&mut apu);
    assert!(!out.is_empty());
    assert!(peak(&out) > 1500, "脉冲声道应有明显输出，峰值={}", peak(&out));
    // 立体声左右声道一致
    assert!(out.chunks(2).all(|c| c[0] == c[1]));

    // 关闭声道后长度计数清零，经过高通滤波器的直流衰减后趋于静音
    apu.write_register(0x4015, 0x00);
    clock(&mut apu, 250_000);
    let tail = drain(&mut apu);
    let last = tail.iter().rev().take(100).map(|s| (*s as i32).abs()).max().unwrap_or(0);
    assert!(last < 50, "关闭声道后应趋于静音，残余={last}");
}

#[test]
fn status_register_reflects_active_channels() {
    let mut apu = Apu::new();
    apu.write_register(0x4015, 0x0F); // 启用 pulse1/2、triangle、noise
    // 各声道关闭 halt，length 表索引 3 -> 长度 2
    apu.write_register(0x4000, 0x00);
    apu.write_register(0x4003, 0x18);
    apu.write_register(0x4004, 0x00);
    apu.write_register(0x4007, 0x18);
    apu.write_register(0x4008, 0x00);
    apu.write_register(0x400B, 0x18);
    apu.write_register(0x400C, 0x00);
    apu.write_register(0x400F, 0x18);
    let st = apu.read_status();
    assert_eq!(st & 0x0F, 0x0F);

    // 长度计数器在时钟推进后递减并最终归零（帧计数器 half-frame 时钟）
    apu.write_register(0x4017, 0x40); // 禁用帧 IRQ，重置序列
    clock(&mut apu, 30000);
    let st2 = apu.read_status();
    assert_eq!(st2 & 0x01, 0, "pulse1 长度计数器应已到期（halt 未置位）");
}

#[test]
fn frame_counter_irq_behavior() {
    let mut apu = Apu::new();
    assert!(!apu.irq_line());
    clock(&mut apu, 29828);
    assert!(!apu.irq_line(), "29828 周期时尚未置位");
    clock(&mut apu, 1);
    assert!(apu.irq_line(), "29829 周期应置位帧 IRQ");

    let st = apu.read_status();
    assert_eq!(st & 0x40, 0x40, "读取 $4015 应返回帧 IRQ 标志");
    assert!(!apu.irq_line(), "读取 $4015 后帧 IRQ 应被清除");

    // $4017 写入 bit6 禁止帧 IRQ
    apu.write_register(0x4017, 0x40);
    clock(&mut apu, 29829);
    assert!(!apu.irq_line(), "inhibit 置位后不应再触发帧 IRQ");
}

#[test]
fn triangle_and_noise_produce_output() {
    let mut apu = Apu::new();
    // triangle：halt + linear reload；level = 127；period 低字节 0xFF，高 = 0
    apu.write_register(0x4015, 0x0C); // triangle + noise
    apu.write_register(0x4008, 0xFF);
    apu.write_register(0x400A, 0xFF);
    apu.write_register(0x400B, 0x08);
    apu.write_register(0x400C, 0x3F); // noise: halt, constant vol 15
    apu.write_register(0x400E, 0x03);
    apu.write_register(0x400F, 0x08);
    clock(&mut apu, 4800);
    let out = drain(&mut apu);
    assert!(peak(&out) > 1500, "三角波/噪声应有明显输出，峰值={}", peak(&out));
}

#[test]
fn dmc_fetches_samples_from_memory() {
    let mut apu = Apu::new();
    // rate index 0（最快），不带 loop，不触发 IRQ
    apu.write_register(0x4010, 0x00);
    apu.write_register(0x4012, 0x02); // 起始地址 $C000 + 2*64 = $C080
    apu.write_register(0x4013, 0x01); // 长度 = 1*16 + 1 = 17 字节
    apu.write_register(0x4015, 0x10);

    let mut requested = Vec::new();
    // 17 字节 × 8 位 × 428 周期 ≈ 58208 周期，这里推进 80000 周期确保取完
    for _ in 0..80_000 {
        apu.clock_cpu();
        apu.service_dmc(|addr| {
            requested.push(addr);
            0xFF
        });
    }
    assert_eq!(requested.first().copied(), Some(0xC080), "首个 DMC 取样地址");
    assert_eq!(requested.len(), 17, "应恰好取完 17 字节取样");
    // 地址连续递增且不跨越 $FFFF
    for w in requested.windows(2) {
        assert_eq!(w[1], w[0].wrapping_add(1));
    }
    assert_eq!(requested.last().copied(), Some(0xC090));
    let out = drain(&mut apu);
    assert!(peak(&out) > 500, "DMC 输出应有电平变化，峰值={}", peak(&out));
}

#[test]
fn apu_state_roundtrip() {
    let mut apu = Apu::new();
    apu.write_register(0x4015, 0x0F);
    apu.write_register(0x4000, 0xBF);
    apu.write_register(0x4002, 0x80);
    apu.write_register(0x4003, 0x08);
    apu.write_register(0x4008, 0xFF);
    apu.write_register(0x400B, 0x08);
    apu.write_register(0x400C, 0x3F);
    apu.write_register(0x400F, 0x08);
    clock(&mut apu, 5000);
    apu.drain_audio(&mut Vec::new());

    let mut w = StateWriter::new();
    apu.save_state(&mut w);
    let data = w.into_inner();

    let run_a = {
        let mut a = apu.clone();
        clock(&mut a, 20000);
        drain(&mut a)
    };
    let run_b = {
        let mut b = Apu::new();
        let mut r = StateReader::new(&data);
        b.load_state(&mut r).unwrap();
        clock(&mut b, 20000);
        drain(&mut b)
    };
    assert_eq!(run_a.len(), run_b.len());
    assert!(run_a == run_b, "APU 读档后的输出应与原路径逐采样一致");
}
