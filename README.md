# TzCAD Studio

面向 Windows 的 CAD 看图工具。推荐从 Rust 版入手，支持多图标签、图层搜索和显隐、点选图元关层或隔离、测量批注，以及图片和参考 PDF 导出。

## Rust 独立看图预览版

Rust 程序使用本机 [GNU LibreDWG](https://www.gnu.org/software/libredwg/) 读取 DWG/DXF。打开图纸时不会启动 AutoCAD 或天正，也不需要预先转换每张图。程序显示标准实体、块以及一部分文件内置的天正代理图形。画布上方可以打开兼容性面板，查看缺失对象、外部参照及精度提示。

天正 T3–T8 图纸能否完整显示取决于图纸内保存的对象与代理图形。缺少有效代理几何的天正对象仍需用天正原生环境复核。外参、ACIS 面域、布局视口、SHX、线型、非实心填充、裁剪及富文本排版存在显示限制。遇到这些提示时，请在原 CAD 环境核对后再用于交付。

## 用本机天正补全

遇到缺少代理几何的天正对象时，可以在顶部点「天正补全」。Windows 版使用已安装的 AutoCAD 2023 和天正 T30 建筑配置（默认 `TArch30V2`），在本机创建副本并分解可恢复对象。原图不写入。补回的图元沿用原句柄和图层；同一文件重新打开时可直接读取本地补全缓存。AutoCAD 有提示时，请在 AutoCAD 窗口处理后等待补全。非标准安装可通过 `TZCAD_ACAD_EXE` 与 `TZCAD_TIANZHENG_PROFILE` 指定程序和配置。

仍有缺失时请查看兼容性提示。补全不会产生缺失的外部参照文件，精确文字、填充及原生布局仍需在天正复核。

## 构建和运行

在 Windows 安装 Rust 1.88 或更新版本、MSVC 构建工具和 Windows SDK。将同一套 LibreDWG 的 `dwgread.exe`、`dxfread.exe` 及其依赖 DLL 放在可执行文件旁的 `libredwg` 目录，也可将目录写入 `TZCAD_LIBREDWG` 或加入 `PATH`。读取工具另行安装。

```powershell
cargo build --locked --release --manifest-path rust-viewer/Cargo.toml
cargo test --locked --release --manifest-path rust-viewer/Cargo.toml
.\rust-viewer\target\release\tzcad-studio.exe
.\rust-viewer\target\release\tzcad-studio.exe --inspect .\sample.dwg
```

导出的图片和 PDF 反映当前空间的可见图层，旁边会生成兼容性报告。测量批注单独保存，与输入图纸的校验值关联。原 DWG/DXF 只读。

## 源码

- [Rust 独立预览版](rust-viewer)
- [历史 C# 实现](TzCadViewer)及[历史功能说明](docs/HANDOFF.md)
- [许可证](LICENSE)
