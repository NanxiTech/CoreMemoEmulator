//! 总线接口：CPU 只通过该 trait 访问内存与外设。

pub trait Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, val: u8);
    /// 取走并清除 NMI 上升沿锁存（PPU 在 vblank 且开启 NMI 时产生）。
    fn take_nmi(&mut self) -> bool;
    /// 当前 IRQ 电平（true 表示有 IRQ 请求）。
    fn irq_line(&self) -> bool;
}
