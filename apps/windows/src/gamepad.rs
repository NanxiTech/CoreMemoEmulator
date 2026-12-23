//! 物理手柄输入：轮询 XInput（Xbox 布局）并映射到统一按键位。

use corememo_core::button;
use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

const ERROR_SUCCESS: u32 = 0;
const STICK_DEADZONE: i16 = 12000;
const TRIGGER_THRESHOLD: u8 = 100;

const GAMEPAD_DPAD_UP: u16 = 0x0001;
const GAMEPAD_DPAD_DOWN: u16 = 0x0002;
const GAMEPAD_DPAD_LEFT: u16 = 0x0004;
const GAMEPAD_DPAD_RIGHT: u16 = 0x0008;
const GAMEPAD_START: u16 = 0x0010;
const GAMEPAD_BACK: u16 = 0x0020;
const GAMEPAD_LEFT_THUMB: u16 = 0x0040;
const GAMEPAD_RIGHT_THUMB: u16 = 0x0080;
const GAMEPAD_LEFT_SHOULDER: u16 = 0x0100;
const GAMEPAD_RIGHT_SHOULDER: u16 = 0x0200;
const GAMEPAD_A: u16 = 0x1000;
const GAMEPAD_B: u16 = 0x2000;
const GAMEPAD_X: u16 = 0x4000;
const GAMEPAD_Y: u16 = 0x8000;

/// 轮询最多 4 个 XInput 手柄，返回每位玩家的按键位掩码（未连接为 0）。
///
/// 每个手柄对应一个玩家（0 号手柄 → P1，1 号 → P2 …），互不干扰。
pub fn poll_players() -> [u32; 4] {
    let mut out = [0u32; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = poll_mask(i as u32);
    }
    out
}

/// 读取指定槽位（0–3）的 XInput 手柄；未连接或槽位越界时返回 0。
pub fn poll_mask(player: u32) -> u32 {
    if player >= 4 {
        return 0;
    }
    unsafe {
        let mut state: XINPUT_STATE = std::mem::zeroed();
        if XInputGetState(player, &mut state) != ERROR_SUCCESS {
            return 0;
        }
        let g = &state.Gamepad;
        let b = g.wButtons;
        let mut mask = 0u32;

        if b & GAMEPAD_DPAD_UP != 0 {
            mask |= button::UP;
        }
        if b & GAMEPAD_DPAD_DOWN != 0 {
            mask |= button::DOWN;
        }
        if b & GAMEPAD_DPAD_LEFT != 0 {
            mask |= button::LEFT;
        }
        if b & GAMEPAD_DPAD_RIGHT != 0 {
            mask |= button::RIGHT;
        }
        if b & GAMEPAD_START != 0 {
            mask |= button::START;
        }
        if b & GAMEPAD_BACK != 0 {
            mask |= button::SELECT;
        }
        if b & GAMEPAD_A != 0 {
            mask |= button::A;
        }
        if b & GAMEPAD_B != 0 {
            mask |= button::B;
        }
        if b & GAMEPAD_X != 0 {
            mask |= button::X;
        }
        if b & GAMEPAD_Y != 0 {
            mask |= button::Y;
        }
        if b & GAMEPAD_LEFT_SHOULDER != 0 {
            mask |= button::L1;
        }
        if b & GAMEPAD_RIGHT_SHOULDER != 0 {
            mask |= button::R1;
        }
        if b & GAMEPAD_LEFT_THUMB != 0 {
            // 街机里左摇杆按下不用于游戏，映射成投币（手柄投币键）。
            mask |= button::L3 | button::COIN;
        }
        if b & GAMEPAD_RIGHT_THUMB != 0 {
            // 右摇杆按下同样作为街机投币键。
            mask |= button::R3 | button::COIN;
        }
        if g.bLeftTrigger > TRIGGER_THRESHOLD {
            mask |= button::L2;
        }
        if g.bRightTrigger > TRIGGER_THRESHOLD {
            mask |= button::R2;
        }

        // 左摇杆（Y 轴向上为正）
        if g.sThumbLX < -STICK_DEADZONE {
            mask |= button::LEFT;
        }
        if g.sThumbLX > STICK_DEADZONE {
            mask |= button::RIGHT;
        }
        if g.sThumbLY > STICK_DEADZONE {
            mask |= button::UP;
        }
        if g.sThumbLY < -STICK_DEADZONE {
            mask |= button::DOWN;
        }
        mask
    }
}
