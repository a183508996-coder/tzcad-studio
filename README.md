# TzCAD Studio

Windows 本地 CAD 看图与图层工作台（C# / WinForms / SkiaSharp），当前版本 **2.2.0 预览版**。

主要用途：打开图纸、缩放/平移、按图层显示，以及点选元素后关闭或隔离对应图层。天正兼容性仍在完善，详见 [交接明细](docs/HANDOFF.md) 和 [测试记录](docs/ACCEPTANCE.md)。

## 运行

从本私有仓库的 Releases 下载 `TzCAD-Studio-2.2.0-win-x64.zip`，完整解压后运行 `TzCadViewer.exe`。请保留同目录的运行时、SkiaSharp 和 `libredwg/`，不要只复制 EXE。

## 已实现

- 多图标签、图层列表和筛选、属性面板、兼容性明细、命令栏。
- 左键选图元并定位图层；右键关闭/隔离该图层；恢复前一次显隐，保留原来冻结/关闭状态。
- 嵌套块、随块颜色/图层、镜像/缩放/平面投影、XCLIP、表格和尺寸缓存块。
- 后台读取、取消、按文件内容缓存、BVH 空间索引。
- 测距/面积、实际特征点捕捉、独立文字批注、闭合轮廓偏移、批注撤销/重做。
- 文字/句柄搜索、PNG、矢量 PDF、打印预览。
- 测量单位/比例设置；批注绑定原图 SHA-256；导出附参考标识与兼容性报告。

## 必须了解的限制

**不能宣称完整适配天正 T3—T8。** 实测两张图中共 175 个天正私有对象只有空代理图形，当前未恢复其几何；另有少量 ACIS 面域未显示。SHX、大字体、富文本、部分填充、拟合样条和布局视口仍有精度限制。

当前以通用 DWG 读取器提供看图能力。下一项核心工作是接入可正确解释天正对象的 AutoCAD/天正环境，获得完整几何并保留图层，再做原生显示对照。增加提示不等于兼容问题已解决。

本版适合辅助看图与批注，不能代替原生 CAD 对关键尺寸和图纸完整性的核对；不支持原生 DWG 编辑写回。

## 操作

- Ctrl+O 打开；滚轮缩放；中键或空格+左键平移；Home 全图。
- 左键选图元 → 右键“关闭图层 / 仅显示图层”；“恢复显隐”还原。
- Ctrl+F 查找文字/句柄。
- D 测距；A 面积（多点后 Enter/双击）；T 文字批注；Esc 退出。
- 单位不明确时先在“工具 → 测量单位/比例”设置，并核对已知尺寸。
- Ctrl+Z / Ctrl+Y 撤销/重做批注。批注保存在独立 `.tzreview.json`，原图不写回。

## 构建

需要 Windows 和 .NET 8 或更新 SDK。

```powershell
dotnet restore TzCadViewer.sln
dotnet build TzCadViewer.sln -c Release
```

DWG 读取另需 LibreDWG 0.15 的 `dwgread.exe` 及依赖 DLL。可复用本仓库预览版运行包中的 `libredwg/`，复制到源码根目录 `dist/libredwg/`，或设置环境变量 `TZCAD_LIBREDWG` 指向工具目录。源码仓库不包含第三方二进制。

```powershell
dotnet publish TzCadViewer/TzCadViewer.csproj -c Release -r win-x64 --self-contained true -o publish
```

## 测试

原始工程 DWG、截图、缓存与本机绝对路径日志不上传。请自行准备本地样图目录。

```powershell
# 几何回归与样图读取/渲染；结果保留在本地 artifacts
# 不提供 DWG 时只执行几何自测
New-Item -ItemType Directory -Force samples | Out-Null
dotnet TzCadViewer/bin/Release/net8.0-windows/TzCadViewer.dll --verify ./samples ./artifacts/regression

# 实际 WinForms 窗口内的程序逻辑测试；测试过程中自动创建并关闭窗口
# 需要包含负荷计算表的既有测试图，测试前先核对工具中的样图断言
dotnet TzCadViewer/bin/Release/net8.0-windows/TzCadViewer.dll --ui-smoke ./samples/example.dwg ./artifacts/ui-smoke
```

`--ui-smoke` 是程序内逻辑测试，不等同于真实鼠标键盘验收；当前部分断言依赖既有样图。`--verify` 结构通过也不等同于天正画面完全准确。

## 依赖与来源

- [LibreDWG](https://www.gnu.org/software/libredwg/) 0.15：独立进程读取 DWG JSON。
- [SkiaSharp](https://github.com/mono/SkiaSharp) 2.88.9：CPU 矢量绘制。
- [Clipper2](https://github.com/AngusJohnson/Clipper2) 2.0.0：面积与轮廓偏移。
- [CADCraft](https://github.com/storytold/cadcraft)：界面组织与公开代理图形设计参考；不依赖 CADCraft 可执行程序，未移植其完整编辑器或品牌资源。

项目源码沿用 MIT；第三方组件保留各自许可证，见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
