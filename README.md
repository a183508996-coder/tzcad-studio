# TzCAD Studio

面向 Windows 的 CAD 看图工具。推荐从 Rust 版入手，支持多图标签、图层搜索和显隐、点选图元关层或隔离、测量批注，以及图片和参考 PDF 导出。

## Rust 独立看图预览版

Rust 程序使用本机 [GNU LibreDWG](https://www.gnu.org/software/libredwg/) 读取 DWG/DXF。打开图纸时不会启动 AutoCAD 或天正，也不需要预先转换每张图。程序显示标准实体、块以及一部分文件内置的天正代理图形。画布上方可以打开兼容性面板，查看缺失对象、外部参照及精度提示。

天正 T3–T8 图纸能否完整显示取决于图纸内保存的对象与代理图形。缺少有效代理几何的天正对象仍需用天正原生环境复核。外参、ACIS 面域、布局视口、SHX、线型、非实心填充、裁剪及富文本排版存在显示限制。遇到这些提示时，请在原 CAD 环境核对后再用于交付。

## 用本机天正补全

遇到缺少代理几何的天正对象时，在顶部点「天正补全」。Windows 版从注册表识别已安装的 AutoCAD 与天正配置。多套安装可以在「天正设置」选择，也可以手动指定 `acad.exe`、天正配置及可选的 `TGStart.exe`。启动器用于首次启动天正并生成配置。路径只保存在本机。命令行可以用 `--native-status` 检查当前识别结果，或用 `TZCAD_ACAD_EXE` 与 `TZCAD_TIANZHENG_PROFILE` 覆盖配置。

补全处理本机副本。补回的图元沿用原句柄和图层，同一文件重新打开时可读取本地缓存。在新电脑上请先正常启动已授权的天正，完成 AutoCAD 配置后再点「重新检测」。如果天正提示缺少本地授权，请先通过天正完成授权。AutoCAD 有提示时请在其窗口处理，再等待补全。本机已验证 AutoCAD 2023 与天正 T30 V2.0。

没有天正授权时也可以用 LibreDWG 打开普通 DWG、DXF 和自带代理图形的图纸。有本机补全缓存时，程序可以直接读取其中的标注、块和其他可恢复图元。若原图缺少所需代理几何及缓存，可向出图方索取绑定外参的标准 DWG 或 DXF。

仍有缺失时请查看兼容性提示。补全不会产生缺失的外部参照文件，精确文字、填充及原生布局仍需在天正复核。

## 构建和运行

在 Windows 安装 Rust 1.88 或更新版本、MSVC 构建工具和 Windows SDK。将同一套 LibreDWG 的 `dwgread.exe`、`dxfread.exe` 及其依赖 DLL 放在可执行文件旁的 `libredwg` 目录，也可将目录写入 `TZCAD_LIBREDWG` 或加入 `PATH`。读取工具另行安装。

```powershell
cargo build --locked --release --manifest-path rust-viewer/Cargo.toml
cargo test --locked --release --manifest-path rust-viewer/Cargo.toml
.\rust-viewer\target\release\tzcad-studio.exe
.\rust-viewer\target\release\tzcad-cli.exe --inspect .\sample.dwg
```

导出的图片和 PDF 反映当前空间的可见图层，旁边会生成兼容性报告。测量批注单独保存，与输入图纸的校验值关联。原 DWG/DXF 只读。

### 无天正授权的读取

在标准标注的显示块缺失时，程序可根据定义点和标注样式恢复一部分线性标注。另行构建并置于程序旁的 [ACIS 助手](rust-acis-helper) 可读取标准 DWG 中的面域和实体边界。两个功能均可用于无缓存的图纸。命令行使用 --inspect-no-cache 比较完全独立的读图结果。ACIS 显示二维轮廓，标注样式和填充仍需复核。

## 源码

- [Rust 独立预览版](rust-viewer)
- [历史 C# 实现](TzCadViewer)及[历史功能说明](docs/HANDOFF.md)
- [许可证](LICENSE)

## 画布旋转、全屏和 MCP

工具栏「旋转」支持每次顺时针或逆时针 90°，也可用 E、Q，或在菜单恢复 0°。全屏使用 F11，Esc 退出。旋转以当前视图中心为轴，测量和图纸数据仍使用原坐标。导出的参考图沿用图纸原方向。

Windows 下双击 tzcad-studio.exe 直接打开浏览窗口。终端命令和 MCP 使用 tzcad-cli.exe。两个程序可放在同一目录，并共用 LibreDWG 和可选的 ACIS 助手。

MCP 通过本地标准输入输出启动，不监听网络。它提供 inspect_drawing、list_layers、list_issues 三个只读工具。调用时传相对于启动目录的 DWG 或 DXF 路径，例如 project/plan.dwg。只为可信 MCP 客户端配置所需图纸目录。

通用 MCP 客户端的 JSON 配置示例

```json
{
  "mcpServers": {
    "tzcad": {
      "command": "C:/Tools/TzCAD/tzcad-cli.exe",
      "args": ["--mcp", "D:/Drawings"]
    }
  }
}
```
