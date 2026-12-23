/*
 * CoreMemoEmulator FFI (C ABI)
 *
 * 供 iOS（Swift / Objective-C 通过 bridging header）、Windows、Linux 桌面前端使用。
 * Android 使用 JNI（com.corememo.app.emu.NativeCore），不直接包含本头文件。
 *
 * 约定：
 *   - 所有函数均不会让 Rust panic 穿越 FFI 边界；出错时返回负错误码（CM_ERR_*）。
 *   - 文本均为 UTF-8，不保证以 '\0' 结尾（CmStr 带长度；写入缓冲区的函数会补 '\0'）。
 *   - 一个 Session 只能在同一线程内使用（Android 为模拟线程），不要跨线程并发调用。
 */

#ifndef COREMEMO_H
#define COREMEMO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ------------------------------------------------------------------------- */
/* 版本与错误码                                                               */
/* ------------------------------------------------------------------------- */

#define CM_API_VERSION 1

#define CM_OK 0
#define CM_ERR_INVALID_ARG (-1)
#define CM_ERR_UNSUPPORTED_CORE (-2)
#define CM_ERR_INVALID_ROM (-3)
#define CM_ERR_UNSUPPORTED_FEATURE (-4)
#define CM_ERR_UNSUPPORTED_SYSTEM (-5)
#define CM_ERR_NO_ROM (-6)
#define CM_ERR_INVALID_STATE (-7)
#define CM_ERR_PANIC (-100)

/* ------------------------------------------------------------------------- */
/* 统一按键位（每个玩家一个 uint32_t 位掩码，与核心 / 前端 / 手柄映射共用）      */
/* ------------------------------------------------------------------------- */

#define CM_BUTTON_A (1u << 0)
#define CM_BUTTON_B (1u << 1)
#define CM_BUTTON_X (1u << 2)
#define CM_BUTTON_Y (1u << 3)
#define CM_BUTTON_SELECT (1u << 4)
#define CM_BUTTON_START (1u << 5)
#define CM_BUTTON_UP (1u << 6)
#define CM_BUTTON_DOWN (1u << 7)
#define CM_BUTTON_LEFT (1u << 8)
#define CM_BUTTON_RIGHT (1u << 9)
#define CM_BUTTON_L1 (1u << 10)
#define CM_BUTTON_R1 (1u << 11)
#define CM_BUTTON_L2 (1u << 12)
#define CM_BUTTON_R2 (1u << 13)
#define CM_BUTTON_L3 (1u << 14)
#define CM_BUTTON_R3 (1u << 15)
#define CM_BUTTON_GUIDE (1u << 16)
/** 街机投币（每个玩家一个：玩家 0/1/2/3 对应 COIN1–COIN4；FC 等主机忽略）。 */
#define CM_BUTTON_COIN (1u << 17)

/* ------------------------------------------------------------------------- */
/* 核心注册表                                                                 */
/* ------------------------------------------------------------------------- */

/* 核心家族 ID：与 corememo-core 的 CoreFamily 一致 */
#define CM_FAMILY_FC 1
#define CM_FAMILY_PS 2
#define CM_FAMILY_PSP 3

typedef struct CmStr {
    const char *ptr; /* UTF-8，不保证以 '\0' 结尾 */
    int32_t len;
} CmStr;

typedef struct CmCoreInfo {
    int32_t id;              /* 核心 ID，用于 cm_session_create */
    int32_t family;          /* CM_FAMILY_* */
    int32_t available;       /* 1 = 已实现可用；0 = 规划中 */
    CmStr name;              /* 显示名称，如 "Famicom / NES" */
    CmStr short_name;        /* 短名称，如 "FC" */
    CmStr description;       /* 能力与限制说明 */
    const CmStr *extensions; /* 前端用于识别该主机 ROM 的扩展名（小写、不含点） */
    int32_t extension_count;
} CmCoreInfo;

int32_t cm_api_version(void);
int32_t cm_core_count(void);

/* 返回的指针在进程生命周期内有效；下标越界返回 NULL。 */
const CmCoreInfo *cm_core_info(int32_t index);

/* 按核心 ID 查找；不存在返回 NULL。 */
const CmCoreInfo *cm_core_find(int32_t id);

/*
 * 把核心信息格式化为一行 UTF-8 文本：
 *   id\tshort_name\tavailable\tname\text1,ext2\tdescription
 * 写入 buf（最多 buf_len - 1 字节，并补 '\0'），返回完整文本字节数（不含 '\0'）。
 * buf 可为 NULL / buf_len 为 0，此时仅返回所需长度；index 越界返回 CM_ERR_INVALID_ARG。
 */
int32_t cm_core_info_text(int32_t index, char *buf, int32_t buf_len);

/* ------------------------------------------------------------------------- */
/* 会话生命周期                                                               */
/* ------------------------------------------------------------------------- */

typedef struct CmSession CmSession;

/* 创建会话；核心未实现或 ID 不存在时返回 NULL。 */
CmSession *cm_session_create(int32_t core_id);

/* 销毁会话（NULL 安全）。 */
void cm_session_destroy(CmSession *session);

/* 载入 ROM（iNES / NES 2.0 数据）。成功返回 CM_OK。 */
int32_t cm_load_rom(CmSession *session, const uint8_t *data, size_t len);

/* 复位主机（保留介质）。 */
void cm_reset(CmSession *session);

/* 逐玩家设置按键位掩码（player = 0..3）。 */
void cm_set_buttons(CmSession *session, int32_t player, uint32_t mask);

/*
 * 用一次性数组设置玩家按键并运行一帧。
 * buttons 可为 NULL（表示全部松开），player_count 取值 0..4。
 */
int32_t cm_run_frame(CmSession *session, const uint32_t *buttons, int32_t player_count);

/* 不改变按键，按当前按键状态运行一帧。 */
int32_t cm_run_frame_current(CmSession *session);

/* 当前帧尺寸（像素）。 */
int32_t cm_frame_width(const CmSession *session);
int32_t cm_frame_height(const CmSession *session);

/* 帧缓冲指针：RGBA8888 字节序，width * height 个 uint32_t，会话销毁前有效。 */
const uint32_t *cm_framebuffer(const CmSession *session);

/* 音频采样率（Hz，FC 为 48000）。 */
int32_t cm_audio_rate(const CmSession *session);

/*
 * 取走待取音频（交错立体声 int16：[L, R, L, R, ...]）。
 * max_shorts 为 out 可容纳的 int16 数量；返回实际写入数量，0 表示暂无数据。
 */
int32_t cm_take_audio(CmSession *session, int16_t *out, size_t max_shorts);

/* 当前待取音频的 int16 数量（不取走）。 */
int32_t cm_audio_pending(const CmSession *session);

/* ------------------------------------------------------------------------- */
/* 即时存档                                                                   */
/* ------------------------------------------------------------------------- */

/*
 * 序列化即时存档。成功返回 CM_OK，*out_data / *out_len 返回堆缓冲，
 * 调用方必须用 cm_free_buffer 释放。
 */
int32_t cm_save_state(CmSession *session, uint8_t **out_data, size_t *out_len);

/* 从即时存档恢复。 */
int32_t cm_load_state(CmSession *session, const uint8_t *data, size_t len);

/* 释放 cm_save_state 返回的缓冲。 */
void cm_free_buffer(uint8_t *ptr, size_t len);

/* ------------------------------------------------------------------------- */
/* 电池存档（SRAM）                                                           */
/* ------------------------------------------------------------------------- */

/* 返回 SRAM 指针并写入 *out_len；无电池存档或未载入 ROM 时返回 NULL 且 *out_len = 0。 */
const uint8_t *cm_sram(const CmSession *session, size_t *out_len);

/* 写入 SRAM 数据；卡带不支持时返回 CM_ERR_UNSUPPORTED_FEATURE。 */
int32_t cm_load_sram(CmSession *session, const uint8_t *data, size_t len);

/* ------------------------------------------------------------------------- */
/* 调试                                                                       */
/* ------------------------------------------------------------------------- */

/* 无副作用读取 CPU 地址空间；成功返回 CM_OK 并写 *out_val。 */
int32_t cm_debug_read(const CmSession *session, uint32_t addr, uint8_t *out_val);

#ifdef __cplusplus
}
#endif

#endif /* COREMEMO_H */
