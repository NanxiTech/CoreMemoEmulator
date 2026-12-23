# 原生库由 Rust 编译为 libcorememo.so，JNI 入口为 com.corememo.app.emu.NativeCore，保持不混淆
-keep class com.corememo.app.emu.NativeCore { *; }
