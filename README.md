# 攻防自动排队-获取游戏时间自定义时间版-Rust

![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)
![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6?logo=windows)
![Release](https://img.shields.io/badge/release-v1.1.0-blue)
![License](https://img.shields.io/badge/license-MIT-green)

剑网三 · 阵营攻防进图排队辅助：**截屏并用内嵌 PP-OCR 模型识别游戏内时钟（游戏服务器时间）→ 到手动设定的目标时刻（精确到毫秒）自动点击游戏内【确定】按钮**。本项目是 C# 版（`攻防自动排队-获取游戏时间自定义时间版-C#`）的 Rust 重构，v1.1.0 起以 **PP-OCR（rec-only）+ ONNX Runtime** 取代数字模板匹配，**无需学习数字、无需任何模板校准**，单文件 exe、免安装。

> ⚠️ **风险提示**：模拟键鼠属于第三方辅助，违反剑网三用户协议，存在封号风险；需管理员权限运行（非提权时以 `runas` 自提权，弹一次 UAC），可能被杀软提示，请自行判断并放行。

## 界面预览

![界面截图](docs/screenshot.png)

## 功能特性

- **框选时钟区域**：全屏变暗截屏，鼠标拖选游戏内 `时:分:秒` 时钟，松开即保存（物理像素坐标）
- **内嵌 PP-OCR 时钟识别（免学习数字）**：随 exe 内嵌 ONNX Runtime 1.32.0 与 PP-OCR 识别模型；识别时对时钟区域裁剪文字带 → 主模型（PP-OCRv6 rec tiny）整行识别 → 解析出 `HH:MM:SS`；主模型结果无法解析或平均字符置信度不足时自动用复核模型（PP-OCRv4 rec）再识别一次
- **时钟偏差校准**：连续约 4.5 秒采样，逐帧 OCR 识别秒数，捕捉秒翻转时刻取中点中位数，估算「游戏时钟 − 本机时钟」毫秒偏差
- **5 秒倒计时抓取【确定】键**：倒计时结束自动记录鼠标坐标，可反复抓取覆盖
- **自定义目标时间**：时 / 分 / 秒 / 毫秒（0–999）手动设置，毫秒可精细微调实际开抢点；点击次数 1–20、点击间隔 10–1000ms 可调
- **高精度待命触发**：以 QPC 高精度时基推算目标时刻，提前约 1.2 秒把光标移到确定键，细睡 + 自旋到点连点，并记录「首击偏差 xx ms」
- **原生 Win32 界面**：GDI 自绘 + 原生 EDIT / BUTTON 子控件；支持 125% / 150% 等 DPI 缩放；主窗口 740×630 固定布局
- **配置兼容**：沿用 `GfQueueHelper.ini`（键名与 C# 版一致，可直接复用旧配置；旧版遗留的 `tpl0`~`tpl9` 键会被忽略）
- **自检齐全**：内置 `--selftest`（合成时钟 OCR 识别/校准/时基）、`--e2e`（模拟时钟窗口真实截屏 OCR 与校准）、`--smoke`（界面截图与控件校验）

## 下载安装

在本仓库 **Releases** 页下载 `v1.1.0` 附件：

| 项目 | 说明 |
|---|---|
| 附件名 | `GF-Auto-Queue-Clock-Rust-v1.1.0.exe`（中文全称「攻防自动排队-获取游戏时间自定义时间版-Rust.exe」；因 GitHub 附件名会剥离中文，发布采用 ASCII 名称） |
| 体积 / SHA-256 | 36,860,928 字节（约 35.2 MB）；`1f5999ad55009edf09e6646b323177b815a0a1f1d695540533637502287349ad` |
| 运行环境 | Windows 10 / 11（x64）；无需 .NET、无需 Python、无需安装运行库（ONNX Runtime 与应用模型已内嵌于 exe） |
| 使用方式 | 双击运行，同意 UAC 提权；内嵌自定义图标。拷贝到其他 Win10/11 电脑即可使用，不带 ini 时按默认参数（目标 19:30:00.000）运行 |

> v1.1.0 变更：识别引擎由「模板匹配 + 学习数字」改为 **内嵌 PP-OCR 整行识别**，不再需要「学习数字 / 自动学习」；窗口按钮精简为 ① 框选时钟区域 / ② 校准时钟 / ③ 抓取确定键 / ④ 开始待命 / 停止；exe 因内嵌运行库与模型增至约 35 MB。
> 首次校准会自动把 `onnxruntime.dll`（约 20.6 MB）解包到 `%TEMP%\GfQueueClockOcrV110\`（一次性，之后复用）；模型本身只在 exe 内，不落盘、运行期不联网。

## 使用方法

前置：游戏使用**窗口化 / 窗口化全屏**，时钟画面可见（独占全屏下截屏可能是黑的）。

1. **① 框选时钟区域**：点按钮后主窗口隐藏并全屏变暗，鼠标拖选游戏内显示 `时:分:秒` 的时钟（只框数字和冒号，尽量贴紧）。松开即保存；Esc 取消。无需学习数字。
2. **② 校准时钟**（约 4.5 秒采样）：保持游戏时钟区域可见（主窗口别挡着，可最小化）。首次会先加载内嵌 OCR 引擎（多花不到 1 秒），采样完成后状态栏显示偏差毫秒数；点击「开始待命」前必须已校准。
3. **③ 抓取确定键**：点按钮后进入 5 秒倒计时，把鼠标移到游戏内【确定】按钮上并保持不动，倒计时结束自动记录坐标。
4. **设置目标时间**：四个框 = 时 / 分 / 秒 / 毫秒（毫秒 0–999，如 `19:30:00` + `050` = 整秒后第 50 毫秒），按游戏服务器时间手动设置；「点击次数」默认 3、「点击间隔(ms)」默认 60，到点后在 1 秒窗口内连点 N 次。
5. **④ 开始待命**：程序按游戏时钟倒计时，距目标约 1.2 秒时把光标移到确定键坐标，到点注入点击；触发后自动停止并在日志里给出「首击偏差 xx ms」。

## 界面状态说明

| 状态项 | 含义 |
|---|---|
| 游戏服务器时间 | 校准后按本机高精度时基 + 偏差推算，显示到毫秒（`HH:MM:SS.fff`） |
| 本机时间 | 本机当日时间（同一高精度时基） |
| 时钟偏差 | 校准结果：游戏时钟比本机快 / 慢多少 ms；重启程序后需重新校准 |
| 时钟识别 | 未框选区域 → PP-OCR 待加载（首次校准自动加载）→ PP-OCR 就绪，待校准 / 已校准 |
| 确定键坐标 | 抓到的屏幕物理像素坐标 |

## 配置文件

`GfQueueHelper.ini` 位于 exe 同目录（首次保存后生成，删掉即恢复默认），键名与 C# 版逐项一致：

`rect=x,y,w,h`、`clickx`、`clicky`、`h`、`m`、`s`、`ms`、`count`、`interval`（旧版 `tpl0`~`tpl9` 模板键读取时忽略，不再写入）。

## 构建

环境要求：Rust 工具链（stable，`x86_64-pc-windows-gnu` 目标，唯一第三方依赖 `ort = 2.0.0-rc.15` 以 `load-dynamic` 动态加载 ONNX Runtime）、MSYS2 binutils（`windres` 编译图标资源）、Python 3（生成图标、拉取内嵌资产）。

```bat
build.cmd
```

脚本依次：`tools\fetch_assets.py` 按固定 SHA-256 下载/校验编译所需资产到 `assets\`（`onnxruntime.dll`、`PP-OCRv6_rec_tiny.onnx`、`ch_PP-OCRv4_rec_infer.onnx` 与许可文本，**资产不入库**，离线构建可手动放置同名文件）→ 生成图标 → 编译图标资源 → `cargo build --release`（模型与运行库经 `include_bytes!` 内嵌）→ 输出中文统一名 exe 与运行包。

> 若使用 GNU 工具链且项目路径含中文，请将 `CARGO_TARGET_DIR` 设为纯 ASCII 目录：`dlltool.exe` 无法正确处理中文路径。

`build.cmd` 默认使用系统 PATH 中的 `cargo`、`windres` 与 `python`；也可设置环境变量 `DEPEND` 指向自定义工具链根目录（内含 `rustup\`、`cargo\`、`tools\msys2-binutils\`），脚本会自动配置 `RUSTUP_HOME`、`CARGO_HOME`、`CARGO_TARGET_DIR` 与 `PATH`。

## 自检

| 命令 | 用途 |
|---|---|
| `--selftest` | 时基、合成时钟位图 OCR 识别（8 组时间 + 文本解析/范围校验）、翻转校准算法；结果写 `selftest.log` |
| `--e2e` | 弹出模拟时钟窗口（真实 GDI 渲染 + 真实屏幕抓取），走「单帧 OCR 识别 → 4 秒 OCR 采样校准」链路；结果写 `e2e.log` |
| `--smoke` | 创建真实主窗口校验原生输入控件焦点与读写、`WS_CLIPCHILDREN`、输入框随校准/待命状态禁用与恢复、按钮命中区域，并离屏渲染主窗口截图（`smoke.png`） |

## 项目结构

| 路径 | 说明 |
|---|---|
| `src/main.rs` | 入口：`--selftest` / `--e2e` / `--smoke`、自提权、panic 兜底写 `%LOCALAPPDATA%\GfQueueHelper\crash.log` |
| `src/ui.rs` | 主窗口自绘与交互、6 个原生数字输入框、日志 EDIT、离屏冒烟渲染 |
| `src/ocr.rs` | 内嵌 PP-OCR 时钟识别（ONNX Runtime 动态加载、文字带裁剪、双引擎 CTC 解码、`HH:MM:SS` 解析与范围校验） |
| `src/calibration.rs` | 秒翻转检测偏差估计与后台 OCR 采样器 |
| `src/hrclock.rs` | 高精度本地当日时基（QPC + `GetSystemTimePreciseAsFileTime` 锚定） |
| `src/region.rs` | 全屏遮罩框选时钟区域 |
| `src/screen.rs` | GDI 截屏 / 内存位图 / 离屏画布 |
| `src/config.rs` | `GfQueueHelper.ini` 读写与容错 |
| `src/win32.rs` | Win32 FFI 声明与 DPI、点击注入辅助 |
| `src/synth.rs` | 合成时钟位图渲染（自检、E2E 与冒烟用） |
| `src/e2e.rs` / `src/selftest.rs` / `src/png.rs` / `src/elevate.rs` | 端到端与自检、PNG 编码、`runas` 提权 |
| `tools/fetch_assets.py` | 按固定 SHA-256 拉取 `assets/`（ONNX Runtime 运行库与 PP-OCR 模型，资产不入库） |
| `tools/make_icon.py` / `tools/preprocess.py` / `tools/icon.rc` / `tools/icon.ico` | 图标生成与 windres 资源 |
| `docs/screenshot.png` | README 界面截图 |
| `build.cmd` / `Cargo.toml` / `Cargo.lock` | 一键构建与依赖声明 |
| `.gitignore` | 排除本机 ini、日志 / 冒烟产物、运行包目录、`*.exe` 与 `assets/`（编译结果走 Release，资产由脚本拉取） |
| `LICENSE` | MIT 许可证 |

## 第三方组件与许可

- **ONNX Runtime 1.32.0**（Microsoft，MIT 许可）：以 `onnxruntime.dll` 形式内嵌并在首次识别时解包到 `%TEMP%`；许可文本由构建脚本拉取到 `assets/LICENSE.onnxruntime.txt` 与 `ThirdPartyNotices.onnxruntime.txt`。
- **PP-OCR 识别模型**（PaddleOCR / RapidOCR ONNX 版，Apache-2.0 许可）：`PP-OCRv6_rec_tiny.onnx` 与 `ch_PP-OCRv4_rec_infer.onnx`（复核模型），由 `tools/fetch_assets.py` 按 SHA-256 拉取、编译期内嵌进 exe。

## 与原 C# 版的差异

| 项 | C# 版 | Rust 版 |
|---|---|---|
| 运行环境 | .NET Framework 4.0+（Win7–11） | 静态链接单文件，**仅保证 Win10 / 11** |
| 可执行文件 | 约 49 KB | 约 35 MB（内嵌 ONNX Runtime 1.32.0 与两个 PP-OCR 识别模型） |
| 识别方式 | 自研模板匹配，需手动框选区域 + 输入读数学习 0–9 数字模板 | 内嵌 PP-OCR rec 整行识别时钟（主识别 + 复核双模型），**无需学习数字** |
| 界面实现 | WinForms 自绘 + 原生子控件 | Win32 自绘 + 原生 EDIT / BUTTON；布局、配色、文案一致，按钮精简掉学习类按钮 |
| 数值输入 | NumericUpDown（带上下箭头） | 原生 EDIT 数字输入框（失焦 / 修改时即时钳制与保存，不支持上下箭头微调） |
| 图标 | 无内嵌自定义图标 | 自绘 16/32/48/256 多尺寸时钟图标并内嵌 exe |
| 自检 / E2E 模拟时钟 | GDI+ 绘制 | GDI 等宽字符格拼接渲染，保证同数字字形一致；不影响真实游戏画面识别 |
| 工具链 | Windows 自带 C# 编译器（.NET Framework） | rustup GNU 工具链 + `ort` crate + MSYS2 binutils |

## 已知边界

- 仅保证 Windows 10 / 11（Rust 1.101 与工具链不再支持 Win7 / 8）。
- 识别失败常见原因：时钟区域没框到数字、框选区域背景太亮或太花、画面在动 / 被遮挡、独占全屏。时钟区域取亮像素（亮度 ≥110）行带裁剪，若找不到文字带则退回整块区域识别。
- 每帧识别需「6 位数字且时/分/秒合法」且平均字符置信度 ≥0.80，否则该帧判失败并走复核模型；两模型都不达标时该帧记失败（校准失败弹窗会带出模型读到的文本与置信度）。真实游戏字体的识别效果需本机实测确认。
- 首次校准需解包 `onnxruntime.dll`（约 20.6 MB）到 `%TEMP%\GfQueueClockOcrV110\`，个别安全软件可能敏感；模型加载约占用数百毫秒到 1 秒。
- 校准精度：秒翻转中点估计，通常误差 ±20–40ms；再加上游戏界面渲染刷新等固定延迟，可用毫秒微调补偿。
- 待命期间不要动鼠标、不要切走游戏窗口、不要遮挡游戏；真实 UAC 提权与游戏内点击手感需本机实测确认。
- 若游戏使用反作弊或拦截模拟输入，本工具无能为力。

## 许可协议

本项目采用 [MIT License](LICENSE) 许可。内嵌的 ONNX Runtime 与 PP-OCR 模型遵循各自许可（见「第三方组件与许可」）。
