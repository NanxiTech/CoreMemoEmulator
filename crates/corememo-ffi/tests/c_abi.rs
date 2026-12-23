//! C ABI（`crates/corememo-ffi/include/corememo.h`）集成测试。

use corememo::*;
use std::ffi::CStr;
use std::ptr;

/// 构建一个最小可运行的 NROM 测试 ROM：16KB PRG，复位后原地 `JMP $8000`。
fn minimal_rom() -> Vec<u8> {
    let mut prg = vec![0xEAu8; 0x4000];
    prg[0] = 0x4C; // JMP $8000
    prg[1] = 0x00;
    prg[2] = 0x80;
    prg[0x3FFC] = 0x00;
    prg[0x3FFD] = 0x80;
    prg[0x3FFA] = 0x00;
    prg[0x3FFB] = 0x80;
    prg[0x3FFE] = 0x00;
    prg[0x3FFF] = 0x80;
    let mut rom = Vec::new();
    rom.extend_from_slice(b"NES\x1a");
    rom.push(1); // 1 x 16KB PRG
    rom.push(1); // 1 x 8KB CHR
    rom.extend_from_slice(&[0x00, 0x00]);
    rom.extend_from_slice(&[0u8; 8]);
    rom.extend_from_slice(&prg);
    rom.extend_from_slice(&[0u8; 8192]);
    rom
}

fn cm_str_to_string(s: &CmStr) -> String {
    unsafe {
        let bytes = std::slice::from_raw_parts(s.ptr as *const u8, s.len as usize);
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[test]
fn registry_is_exposed_over_c_abi() {
    assert_eq!(cm_api_version(), 1);
    assert_eq!(cm_core_count(), 4);

    let fc = unsafe { &*cm_core_info(0) };
    assert_eq!(fc.id, 1);
    assert_eq!(fc.family, 1);
    assert_eq!(fc.available, 1);
    assert_eq!(cm_str_to_string(&fc.short_name), "FC");
    assert_eq!(fc.extension_count, 4);
    let exts = unsafe { std::slice::from_raw_parts(fc.extensions, fc.extension_count as usize) };
    assert_eq!(cm_str_to_string(&exts[0]), "nes");

    let ps = unsafe { &*cm_core_find(2) };
    assert_eq!(ps.id, 2);
    assert_eq!(ps.available, 1);
    assert_eq!(cm_str_to_string(&ps.short_name), "PS");
    let psp = unsafe { &*cm_core_find(3) };
    assert_eq!(psp.family, 3);
    assert_eq!(psp.available, 0);

    assert!(cm_core_info(99).is_null());
    assert!(cm_core_find(42).is_null());
}

#[test]
fn core_info_text_writes_nul_terminated_utf8() {
    // 先问长度
    let needed = unsafe { cm_core_info_text(0, ptr::null_mut(), 0) };
    assert!(needed > 10);
    let mut buf = vec![0i8; needed as usize + 1];
    let written = unsafe { cm_core_info_text(0, buf.as_mut_ptr(), buf.len() as i32) };
    assert_eq!(written, needed);
    let s = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap();
    let cols: Vec<&str> = s.split('\t').collect();
    assert_eq!(cols[0], "1");
    assert_eq!(cols[1], "FC");
    assert_eq!(cols[2], "1");
    assert_eq!(cols[3], "Famicom / NES");
    assert_eq!(cols[4], "nes,fds,unf,unif");

    // 截断：返回完整长度，但只写入 buf_len - 1 字节并补 0
    let mut small = vec![0i8; 8];
    let written = unsafe { cm_core_info_text(0, small.as_mut_ptr(), small.len() as i32) };
    assert_eq!(written, needed);
    let s = unsafe { CStr::from_ptr(small.as_ptr()) }.to_str().unwrap();
    assert_eq!(s.len(), 7);
    assert!(s.starts_with("1\tFC"));

    assert_eq!(unsafe { cm_core_info_text(99, ptr::null_mut(), 0) }, CM_ERR_INVALID_ARG);
}

#[test]
fn session_lifecycle_and_frame_output() {
    let s = cm_session_create(1);
    assert!(!s.is_null());
    // PS 核心已实现，可以创建会话；未实现的 PSP 核心无法创建
    let ps_session = cm_session_create(2);
    assert!(!ps_session.is_null());
    unsafe { cm_session_destroy(ps_session) };
    assert!(cm_session_create(3).is_null());

    let rom = minimal_rom();
    assert_eq!(unsafe { cm_load_rom(s, rom.as_ptr(), rom.len()) }, CM_OK);
    assert_eq!(unsafe { cm_frame_width(s) }, 256);
    assert_eq!(unsafe { cm_frame_height(s) }, 240);
    assert_eq!(unsafe { cm_audio_rate(s) }, 48_000);

    let buttons = [0u32; 4];
    assert_eq!(unsafe { cm_run_frame(s, buttons.as_ptr(), 1) }, CM_OK);
    let fb = unsafe { cm_framebuffer(s) };
    assert!(!fb.is_null());
    let pixels = unsafe { std::slice::from_raw_parts(fb, 256 * 240) };
    // 未开启渲染（PPU mask = 0）且程序不写 PPU 寄存器时，整帧应为调色板背景色
    assert!(pixels.iter().all(|&p| p == pixels[0]));
    assert_eq!(pixels[0] >> 24, 0xFF);

    // 音频：跑几帧后应能取到采样，且数量为偶数（交错立体声）
    for _ in 0..3 {
        unsafe { cm_run_frame_current(s) };
    }
    let pending = unsafe { cm_audio_pending(s) };
    assert!(pending > 0);
    let mut audio = vec![0i16; pending as usize];
    let got = unsafe { cm_take_audio(s, audio.as_mut_ptr(), audio.len()) };
    assert_eq!(got, pending);
    assert_eq!(got % 2, 0);
    assert_eq!(unsafe { cm_audio_pending(s) }, 0);

    unsafe { cm_session_destroy(s) };
    // NULL 安全
    unsafe { cm_session_destroy(ptr::null_mut()) };
}

#[test]
fn state_save_and_load_roundtrip_via_c_abi() {
    let s = cm_session_create(1);
    let rom = minimal_rom();
    assert_eq!(unsafe { cm_load_rom(s, rom.as_ptr(), rom.len()) }, CM_OK);
    let buttons = [0u32; 4];
    for _ in 0..3 {
        unsafe { cm_run_frame(s, buttons.as_ptr(), 1) };
    }
    unsafe { cm_take_audio(s, vec![0i16; 8192].as_mut_ptr(), 8192) };

    let mut out_ptr: *mut u8 = ptr::null_mut();
    let mut out_len: usize = 0;
    assert_eq!(unsafe { cm_save_state(s, &mut out_ptr, &mut out_len) }, CM_OK);
    assert!(!out_ptr.is_null());
    assert!(out_len > 1000);
    let snapshot = unsafe { std::slice::from_raw_parts(out_ptr, out_len) }.to_vec();

    // 继续运行，改变状态
    for _ in 0..2 {
        unsafe { cm_run_frame_current(s) };
    }
    // 载入存档
    assert_eq!(unsafe { cm_load_state(s, snapshot.as_ptr(), snapshot.len()) }, CM_OK);
    unsafe { cm_free_buffer(out_ptr, out_len) };

    // 再保存一次应得到完全一致的数据
    let mut p2: *mut u8 = ptr::null_mut();
    let mut l2: usize = 0;
    assert_eq!(unsafe { cm_save_state(s, &mut p2, &mut l2) }, CM_OK);
    let snap2 = unsafe { std::slice::from_raw_parts(p2, l2) };
    assert_eq!(snap2, &snapshot[..]);
    unsafe { cm_free_buffer(p2, l2) };

    // 非法存档 → CM_ERR_INVALID_STATE
    let bad = [0u8; 32];
    assert_eq!(unsafe { cm_load_state(s, bad.as_ptr(), bad.len()) }, CM_ERR_INVALID_STATE);

    unsafe { cm_session_destroy(s) };
}

#[test]
fn error_paths_and_sram_and_debug_read() {
    let s = cm_session_create(1);
    let bad_rom = b"not a rom";
    assert_eq!(unsafe { cm_load_rom(s, bad_rom.as_ptr(), bad_rom.len()) }, CM_ERR_INVALID_ROM);

    // 未载入 ROM 时调试读取失败
    let mut val: u8 = 0;
    assert_eq!(unsafe { cm_debug_read(s, 0x8000, &mut val) }, CM_ERR_NO_ROM);

    let rom = minimal_rom();
    assert_eq!(unsafe { cm_load_rom(s, rom.as_ptr(), rom.len()) }, CM_OK);
    assert_eq!(unsafe { cm_debug_read(s, 0x8000, &mut val) }, CM_OK);
    assert_eq!(val, 0x4C);

    // 无电池存档卡带：sram 为 NULL
    let mut n = 123usize;
    assert!(unsafe { cm_sram(s, &mut n) }.is_null());
    assert_eq!(n, 0);
    assert_eq!(unsafe { cm_load_sram(s, [0u8; 4].as_ptr(), 4) }, CM_ERR_UNSUPPORTED_FEATURE);

    // 空指针 / 非法句柄保护
    assert_eq!(unsafe { cm_run_frame(ptr::null_mut(), ptr::null(), 0) }, CM_ERR_INVALID_ARG);
    assert_eq!(unsafe { cm_load_rom(ptr::null_mut(), rom.as_ptr(), rom.len()) }, CM_ERR_INVALID_ARG);
    assert_eq!(unsafe { cm_load_state(s, ptr::null(), 1) }, CM_ERR_INVALID_ARG);
    unsafe { cm_session_destroy(s) };
}
