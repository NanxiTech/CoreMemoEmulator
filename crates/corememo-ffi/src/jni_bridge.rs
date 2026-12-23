//! Android JNI 桥接：对应 Kotlin 侧的 `com.corememo.app.emu.NativeCore`。
//!
//! 所有函数都接收会话句柄（`jlong`，即 `*mut Session`）；句柄 0 / 非法句柄返回错误码或 null。

use crate::{error_code, CM_ERR_INVALID_ARG, CM_ERR_NO_ROM, CM_OK};
use crate::Session;
use jni::objects::{JByteArray, JClass, JShortArray};
use jni::sys::{jbyteArray, jint, jlong, jobject, jshort, jstring};
use jni::JNIEnv;
use std::ptr;

#[inline]
fn session<'a>(handle: jlong) -> Option<&'a mut Session> {
    if handle == 0 {
        None
    } else {
        Some(unsafe { &mut *(handle as *mut Session) })
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeApiVersion(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    crate::cm_api_version()
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeCoreCount(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    crate::cm_core_count()
}

/// 返回 `id\tshort_name\tavailable\tname\text1,ext2\tdescription`；下标越界返回 null。
#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeCoreInfoText(
    env: JNIEnv,
    _class: JClass,
    index: jint,
) -> jstring {
    match crate::rust_core_info_text(index) {
        Some(text) => match env.new_string(text) {
            Ok(s) => s.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        None => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeCreate(
    _env: JNIEnv,
    _class: JClass,
    core_id: jint,
) -> jlong {
    crate::cm_session_create(core_id) as jlong
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeDestroy(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        unsafe { crate::cm_session_destroy(handle as *mut Session) };
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeLoadRom(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    rom: JByteArray,
) -> jint {
    let Some(s) = session(handle) else { return CM_ERR_INVALID_ARG };
    let data = match env.convert_byte_array(&rom) {
        Ok(d) => d,
        Err(_) => return CM_ERR_INVALID_ARG,
    };
    match s.load_rom(&data) {
        Ok(()) => CM_OK,
        Err(e) => error_code(&e),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeReset(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if let Some(s) = session(handle) {
        s.core.reset();
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeSetButtons(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    player: jint,
    mask: jint,
) {
    if let Some(s) = session(handle) {
        if (0..4).contains(&player) {
            s.buttons[player as usize] = mask as u32;
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeRunFrame(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    match session(handle) {
        Some(s) => s.run_frame(),
        None => CM_ERR_INVALID_ARG,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeFrameWidth(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    session(handle).map(|s| s.core.frame_width() as jint).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeFrameHeight(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    session(handle).map(|s| s.core.frame_height() as jint).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeAudioRate(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    session(handle).map(|s| s.core.audio_rate() as jint).unwrap_or(0)
}

/// 返回直接指向核心帧缓冲的 ByteBuffer（RGBA8888，`width*height*4` 字节，零拷贝）。
#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeFramebuffer(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jobject {
    let Some(s) = session(handle) else { return ptr::null_mut() };
    let fb = s.framebuffer();
    if fb.is_empty() {
        return ptr::null_mut();
    }
    let ptr = fb.as_ptr() as *mut u8;
    let len = fb.len() * std::mem::size_of::<u32>();
    // 指针指向核心帧缓冲，生命周期与会话一致（会话销毁后调用方不得再使用该 ByteBuffer）
    match unsafe { env.new_direct_byte_buffer(ptr, len) } {
        Ok(buf) => buf.as_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// 把待取音频写入调用方提供的 ShortArray（交错立体声 16 位），返回写入的 short 数。
#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeTakeAudio(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    out: JShortArray,
) -> jint {
    let Some(s) = session(handle) else { return 0 };
    let n = match env.get_array_length(&out) {
        Ok(n) => n as usize,
        Err(_) => return 0,
    };
    if n == 0 {
        return 0;
    }
    let mut buf = vec![0i16; n];
    let written = s.take_audio(&mut buf);
    if written > 0 {
        let shorts: &[jshort] = &buf[..written];
        if env.set_short_array_region(&out, 0, shorts).is_err() {
            return 0;
        }
    }
    written as jint
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeAudioPending(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    session(handle).map(|s| s.audio_pending.len() as jint).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeSaveState(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jbyteArray {
    let Some(s) = session(handle) else { return ptr::null_mut() };
    match s.save_state() {
        Ok(data) => match env.byte_array_from_slice(&data) {
            Ok(arr) => arr.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        Err(_) => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeLoadState(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    data: JByteArray,
) -> jint {
    let Some(s) = session(handle) else { return CM_ERR_INVALID_ARG };
    let bytes = match env.convert_byte_array(&data) {
        Ok(d) => d,
        Err(_) => return CM_ERR_INVALID_ARG,
    };
    match s.load_state(&bytes) {
        Ok(()) => CM_OK,
        Err(e) => error_code(&e),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeSram(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jbyteArray {
    let Some(s) = session(handle) else { return ptr::null_mut() };
    match s.core.sram() {
        Some(data) => match env.byte_array_from_slice(data) {
            Ok(arr) => arr.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        None => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeLoadSram(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    data: JByteArray,
) -> jint {
    let Some(s) = session(handle) else { return CM_ERR_INVALID_ARG };
    let bytes = match env.convert_byte_array(&data) {
        Ok(d) => d,
        Err(_) => return CM_ERR_INVALID_ARG,
    };
    if s.core.set_sram(&bytes) {
        CM_OK
    } else {
        crate::CM_ERR_UNSUPPORTED_FEATURE
    }
}

#[no_mangle]
pub extern "system" fn Java_com_corememo_app_emu_NativeCore_nativeDebugRead(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    addr: jint,
) -> jint {
    let Some(s) = session(handle) else { return CM_ERR_INVALID_ARG };
    match s.core.debug_read(addr as u32) {
        Some(v) => v as jint,
        None => CM_ERR_NO_ROM,
    }
}

// 保留：给 Kotlin 侧错误码常量的一致性检查
#[allow(dead_code)]
const _: () = {
    let _ = ptr::null::<u8>();
};
