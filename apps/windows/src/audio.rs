//! Windows 音频输出：WinMM waveOut，48 kHz 立体声 16-bit PCM，多缓冲轮换。

use std::mem::size_of;
use windows_sys::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, HWAVEOUT, WAVEHDR, WAVEFORMATEX,
};

const NUM_BUFFERS: usize = 4;
/// 每块 2048 个 i16 = 4096 字节 = 1024 个立体声帧 ≈ 21.3 ms @ 48 kHz
const BUFFER_SHORTS: usize = 2048;
const MMSYSERR_NOERROR: u32 = 0;
const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
const CALLBACK_NULL: u32 = 0;
const WAVE_FORMAT_PCM: u16 = 1;
const WHDR_DONE: u32 = 0x0000_0001;

pub struct AudioOut {
    handle: HWAVEOUT,
    headers: Box<[WAVEHDR; NUM_BUFFERS]>,
    buffers: Box<[[i16; BUFFER_SHORTS]; NUM_BUFFERS]>,
    queued: [bool; NUM_BUFFERS],
    fill: Vec<i16>,
    next_slot: usize,
}

impl AudioOut {
    /// 打开默认输出设备；失败（无音频设备等）返回 `None`，模拟器仍可静音运行。
    pub fn open(sample_rate: u32) -> Option<Self> {
        unsafe {
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM,
                nChannels: 2,
                nSamplesPerSec: sample_rate,
                nAvgBytesPerSec: sample_rate * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut handle: HWAVEOUT = std::ptr::null_mut();
            let r = waveOutOpen(
                &mut handle,
                WAVE_MAPPER,
                &fmt,
                0,
                0,
                CALLBACK_NULL,
            );
            if r != MMSYSERR_NOERROR {
                return None;
            }

            let mut audio = Self {
                handle,
                headers: Box::new(std::mem::zeroed()),
                buffers: Box::new([[0i16; BUFFER_SHORTS]; NUM_BUFFERS]),
                queued: [false; NUM_BUFFERS],
                fill: Vec::with_capacity(BUFFER_SHORTS * 2),
                next_slot: 0,
            };

            for i in 0..NUM_BUFFERS {
                let h = &mut audio.headers[i];
                h.lpData = audio.buffers[i].as_mut_ptr() as *mut u8;
                h.dwBufferLength = (BUFFER_SHORTS * 2) as u32;
                h.dwFlags = 0;
                h.dwLoops = 0;
                let r = waveOutPrepareHeader(
                    audio.handle,
                    h,
                    size_of::<WAVEHDR>() as u32,
                );
                if r != MMSYSERR_NOERROR {
                    waveOutClose(audio.handle);
                    return None;
                }
            }
            Some(audio)
        }
    }

    /// 追加音频样本（交错立体声 i16），凑满一块后送入驱动。
    pub fn push(&mut self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        self.fill.extend_from_slice(samples);
        while self.fill.len() >= BUFFER_SHORTS {
            if !self.flush_one() {
                break;
            }
            self.fill.drain(..BUFFER_SHORTS);
        }
        // 设备长时间不可写时丢弃最旧数据，避免音频积压与延迟
        let max_fill = BUFFER_SHORTS * 4;
        if self.fill.len() > max_fill {
            let drop_n = self.fill.len() - BUFFER_SHORTS;
            self.fill.drain(..drop_n);
        }
    }

    fn flush_one(&mut self) -> bool {
        let mut slot = None;
        for k in 0..NUM_BUFFERS {
            let i = (self.next_slot + k) % NUM_BUFFERS;
            if !self.queued[i] || (self.headers[i].dwFlags & WHDR_DONE) != 0 {
                slot = Some(i);
                break;
            }
        }
        let Some(i) = slot else { return false };

        self.buffers[i][..BUFFER_SHORTS].copy_from_slice(&self.fill[..BUFFER_SHORTS]);
        let h = &mut self.headers[i];
        h.dwBufferLength = (BUFFER_SHORTS * 2) as u32;
        h.dwFlags &= !WHDR_DONE;
        let r = unsafe { waveOutWrite(self.handle, h, size_of::<WAVEHDR>() as u32) };
        if r != MMSYSERR_NOERROR {
            self.queued[i] = false;
            return false;
        }
        self.queued[i] = true;
        self.next_slot = (i + 1) % NUM_BUFFERS;
        true
    }

    /// 立即停止并清空队列（退出游戏 / 静音 / 重置时调用）。
    pub fn reset(&mut self) {
        unsafe {
            waveOutReset(self.handle);
        }
        self.queued = [false; NUM_BUFFERS];
        self.fill.clear();
        self.next_slot = 0;
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.handle);
            for i in 0..NUM_BUFFERS {
                waveOutUnprepareHeader(
                    self.handle,
                    &mut self.headers[i],
                    size_of::<WAVEHDR>() as u32,
                );
            }
            waveOutClose(self.handle);
        }
    }
}
