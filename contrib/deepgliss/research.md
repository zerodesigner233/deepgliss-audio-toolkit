# AU-05 · DeepGliss 上游 issue 调研

- 仓库：https://github.com/JoshuaPostel/DeepGliss (VST2 插件，Rust，alpha 0.1.x，GPLv3)
- 调研日期：2026-12-21
- 调研方式：`gh issue list --state open` + `gh issue view`（逐条拉取 body/comments）+ 源码 `src/lib.rs`、`src/midi/paths.rs`、`src/midi/mapper.rs` 核对
- 本机线索：`D:/Hermes/work/deepgliss_shim/deepgliss_shim.c`（canDo 一律 yes 导致 Cakewalk 判 "NOT a VST plugin" 的 shim 证据）

## 1. 范围与方法

本次调研覆盖 DeepGliss 仓库全部 **open** issues（共 22 条，#1–#27，其中 #13/#17/#24/#25/#26 已关闭）。每条结论附 issue 链接与编号，未做实机复现的条目标注 "未实机复现"。

分类口径（与 brief 一致）：
- **P0 可复现 bug**：用户可稳定复现、有明确故障现象、可小步修复的缺陷
- **P1 构建文档**：构建/打包/文档类问题
- **P2 小 bug**：轻微、非阻塞的缺陷
- **排除**：功能增强（enhancement）、社区展示（showcase）、实验性功能、代码重构、DSP 大改

## 2. 分类总览

| # | 标题 | labels | 分类 | 一句话理由 |
|---|---|---|---|---|
| [#27](https://github.com/JoshuaPostel/DeepGliss/issues/27) | Microsoft Visual C++ Runtime Error in Reaper | — | P0 | Reaper 加载即崩溃，运行时终止 |
| [#23](https://github.com/JoshuaPostel/DeepGliss/issues/23) | [BUG] No UI in Ableton11 on Macos | — | P0 | 空白黑窗，参数不生效 |
| [#22](https://github.com/JoshuaPostel/DeepGliss/issues/22) | Investigate retina/HiDPI display issues | — | P2 | 显示缩放，非阻塞 |
| [#21](https://github.com/JoshuaPostel/DeepGliss/issues/21) | Bug using DeepGliss in Reason 12 (via Bluecat's Patchwork) | — | P0 | DAW 崩溃无报错 |
| [#20](https://github.com/JoshuaPostel/DeepGliss/issues/20) | DeepGliss vs Cakewalk by Bandlab | — | P0 | 扫描后不注册，"NOT a VST plugin" |
| [#19](https://github.com/JoshuaPostel/DeepGliss/issues/19) | Reaper: FX UI is chopped off | — | P0 | UI 被裁切 |
| [#18](https://github.com/JoshuaPostel/DeepGliss/issues/18) | Does not work in Ableton 11.1.6 on apple silicon | — | P0 | 架构不支持（VST2 无 arm64） |
| [#16](https://github.com/JoshuaPostel/DeepGliss/issues/16) | Build without Rust nightly | — | P1 | nightly feature 阻塞打包 |
| [#15](https://github.com/JoshuaPostel/DeepGliss/issues/15) | Cannot edit preset filename on Windows in Ableton | bug | P0 | 预设文件名不可编辑 |
| [#14](https://github.com/JoshuaPostel/DeepGliss/issues/14) | Zoom out piano and timeline to display all notes played | enhancement | 排除 | 功能增强 |
| [#12](https://github.com/JoshuaPostel/DeepGliss/issues/12) | Showcase Sounds: share your sounds and songs here! | — | 排除 | 社区展示帖 |
| [#11](https://github.com/JoshuaPostel/DeepGliss/issues/11) | Add presets to binary | enhancement | 排除 | 功能增强 |
| [#10](https://github.com/JoshuaPostel/DeepGliss/issues/10) | Showcase Presets: share your .preset files here! | — | 排除 | 社区展示帖 |
| [#9](https://github.com/JoshuaPostel/DeepGliss/issues/9) | Add color themes | enhancement | 排除 | 功能增强 |
| [#8](https://github.com/JoshuaPostel/DeepGliss/issues/8) | Improve code quality | — | 排除 | 重构任务 |
| [#7](https://github.com/JoshuaPostel/DeepGliss/issues/7) | Experimental: add option to always use 15 channels | enhancement | 排除 | 实验性功能 |
| [#6](https://github.com/JoshuaPostel/DeepGliss/issues/6) | ChordMap::Flipped does not always bend channels to middle note | bug | P0 | 弯音映射错误（4/8→3 音） |
| [#5](https://github.com/JoshuaPostel/DeepGliss/issues/5) | Popping at the start of some new chords when live | bug | P0 | 音频爆音 |
| [#4](https://github.com/JoshuaPostel/DeepGliss/issues/4) | Path::Step last bend does not get passed to DAW | bug | P0 | 最后一步弯音丢失 |
| [#3](https://github.com/JoshuaPostel/DeepGliss/issues/3) | Leverage DAW's TimeInfo | enhancement | 排除 | 功能增强 |
| [#2](https://github.com/JoshuaPostel/DeepGliss/issues/2) | Replace periods parameter with frequency parameter | enhancement | 排除 | 功能增强 |
| [#1](https://github.com/JoshuaPostel/DeepGliss/issues/1) | Bezier curve bend path | enhancement | 排除 | 功能增强（需 egui 大升级） |

计数：P0 = 10 条，P1 = 1 条，P2 = 1 条，排除 = 10 条（合计 22）。

## 3. P0 详情与源码根因

### #20 DeepGliss vs Cakewalk by Bandlab — https://github.com/JoshuaPostel/DeepGliss/issues/20
- 现象：Cakewalk 扫描 DeepGliss.dll 后不注册，菜单中不可加载。
- 根因（源码 `src/lib.rs` `can_do()`）：`_ => Yes` 对所有 CanDo 一律返回 Yes，包括 `noRealTime`；Cakewalk 询问 canDo("noRealTime") 得到 Yes，判定插件不能实时运行，扫描日志写 "NOT a VST plugin"。
- 证据：本机 shim `deepgliss_shim.c` 通过拦截 effCanDo(51) 对 "noRealTime" 返回 0、其余只对白名单返回 1，Cakewalk 即可注册。说明根因确认。
- 修复方向：`can_do()` 默认分支改为 `No`（或 `Maybe`），仅白名单返回 Yes。

### #4 Path::Step last bend does not get passed to DAW — https://github.com/JoshuaPostel/DeepGliss/issues/4
- 现象：Step 路径的最后一步弯音未送到 DAW。
- 根因（源码 `src/midi/paths.rs` `get_step_bend()`）：`n_steps = (t / x_step).floor()`；当 t 因浮点/宿主时序永远达不到 1.0 时，最后一步永远落不到，target_bend 不被发送。
- 修复方向：issue 建议把 steps 在时间上整体前移一个 epsilon，或在 t≥1-ε 时 clamp 到 periods。

### #5 Popping at the start of some new chords when live — https://github.com/JoshuaPostel/DeepGliss/issues/5
- 现象：现场演奏新和弦起始处送出大幅负弯音，录音回放正常。
- 根因（源码 `src/midi/paths.rs` `BendPath::bend()` / `get_linear_bend()`）：首帧 t≈0（或 epsilon）代入 `(time-start)/(stop-start)`，当分母极小或 t 为 0 时产生异常弯音值；宿主对 automation 做平滑掩盖了录音回放。
- 修复方向：t ≤ epsilon 时直接返回 start_bend；或对分母做下限保护。

### #6 ChordMap::Flipped does not always bend channels to middle note — https://github.com/JoshuaPostel/DeepGliss/issues/6
- 现象：4 或 8 音和弦弯到 3 音和弦时，通道未弯到中音。
- 根因（源码 `src/midi/mapper.rs` `get_flipped_mapping()` Greater 分支）：group_size 与 mid_channels 计算在 n_channels 不整除 n_target_notes 时偏差，mid 通道数计算 `(n_channels - top - bot)` 可能为负/错位。
- 修复方向：重新推导 Greater 分支的分组公式，补单元测试覆盖 4→3、8→3。

### #19 Reaper: FX UI is chopped off — https://github.com/JoshuaPostel/DeepGliss/issues/19
- 现象：Reaper 6.64 Win10 UI 被裁切；HiDPI 兼容模式下正常。
- 根因（comment）：baseview/egui-baseview 旧版本 HiDPI 缩放问题；0.1.7 已部分缓解但未根治。
- 修复方向：升级 baseview/egui-baseview 依赖；未实机复现。

### #23 [BUG] No UI in Ableton11 on Macos — https://github.com/JoshuaPostel/DeepGliss/issues/23
- 现象：Ableton 11.0.12 / macOS Mojave / Intel，空白黑窗 + 灰线，参数无效。
- 根因：likely 与 #22 HiDPI/显示初始化相关（作者 comment 关联 #22）。
- 未实机复现。

### #27 Microsoft Visual C++ Runtime Error in Reaper — https://github.com/JoshuaPostel/DeepGliss/issues/27
- 现象：Reaper Win10 加载插件 → MSVC Runtime Error → 崩溃；独立进程模式仅抑制崩溃，UI 仍不显示且功能异常。
- 未实机复现；可能与 panic/unwrap 或 UI 初始化失败。

### #21 Bug using DeepGliss in Reason 12 (via Bluecat's Patchwork) — https://github.com/JoshuaPostel/DeepGliss/issues/21
- 现象：通过 Bluecat Patchwork 加载时 DAW 崩溃无报错。
- 未实机复现。

### #18 Does not work in Ableton 11.1.6 on apple silicon — https://github.com/JoshuaPostel/DeepGliss/issues/18
- 现象：无 arm64 构建，Apple Silicon 原生 Ableton 无法加载。
- 修复方向：提供 aarch64-apple-darwin 构建或 VST3/AU 移植（后者为 stretch goal）。

### #15 Cannot edit preset filename on Windows in Ableton — https://github.com/JoshuaPostel/DeepGliss/issues/15
- 现象：Windows + Ableton 下预设文件名字段不可编辑。
- 未实机复现；可能与 egui TextEdit 在宿主窗口焦点处理。

## 4. P1 构建文档

### #16 Build without Rust nightly — https://github.com/JoshuaPostel/DeepGliss/issues/16
- 现象：openSUSE 打包失败，`error[E0554]: #![feature] may not be used on the stable release channel`，用到 `div_duration`、`derive_default_enum`、`map_first_last`。
- 修复方向：重写这三处以兼容 stable Rust；作者回复愿意做但低优先级。

## 5. P2 小 bug

### #22 Investigate retina/HiDPI display issues — https://github.com/JoshuaPostel/DeepGliss/issues/22
- 现象：部分宿主/平台 UI 裁切或缩放异常；与 #19/#23 相关。
- 修复方向：baseview HiDPI 支持；作者已标 investigate。

## 6. 排除项（enhancement / showcase / refactor / 实验性）

| # | 标题 | 排除理由 |
|---|---|---|
| [#14](https://github.com/JoshuaPostel/DeepGliss/issues/14) | Zoom out piano and timeline | UI 功能增强 |
| [#12](https://github.com/JoshuaPostel/DeepGliss/issues/12) | Showcase Sounds | 社区展示帖，非缺陷 |
| [#11](https://github.com/JoshuaPostel/DeepGliss/issues/11) | Add presets to binary | 功能增强 |
| [#10](https://github.com/JoshuaPostel/DeepGliss/issues/10) | Showcase Presets | 社区展示帖，非缺陷 |
| [#9](https://github.com/JoshuaPostel/DeepGliss/issues/9) | Add color themes | 功能增强 |
| [#8](https://github.com/JoshuaPostel/DeepGliss/issues/8) | Improve code quality | 重构任务，非用户可见缺陷 |
| [#7](https://github.com/JoshuaPostel/DeepGliss/issues/7) | Experimental: always use 15 channels | 实验性功能 |
| [#3](https://github.com/JoshuaPostel/DeepGliss/issues/3) | Leverage DAW's TimeInfo | 功能增强 |
| [#2](https://github.com/JoshuaPostel/DeepGliss/issues/2) | Replace periods with frequency | 功能增强 |
| [#1](https://github.com/JoshuaPostel/DeepGliss/issues/1) | Bezier curve bend path | 功能增强，需 egui≥0.17 大升级（DSP/UI 大改） |

## 7. 3 个候选 + 复现步骤草案

### 候选 A · issue #20（Cakewalk 注册失败）— 推荐优先
- 目标：修复 `can_do()` 盲目 Yes，使 Cakewalk 能注册插件。
- 修改点：`src/lib.rs` `can_do()` 默认分支 `_ => Yes` → `_ => vst::api::Supported::No`（或 Maybe），白名单保持 Yes。
- 复现步骤草案：
  1. Windows 10，安装 Cakewalk by BandLab 最新版。
  2. 将 DeepGliss.dll 放入 VST 扫描目录，触发 Cakewalk VST 扫描。
  3. 期望（修复前）：扫描日志 VstScanSandbox.log 出现 "NOT a VST plugin"，插件不注册。
  4. 期望（修复后）：扫描通过，插件出现在乐器/效果器菜单，可加载并发声。
- 验证：对比 shim（`deepgliss_shim.c`）行为——shim 拦截后 Cakewalk 即可注册，证明根因。

### 候选 B · issue #5（现场演奏爆音）
- 目标：消除新和弦起始处的大幅负弯音。
- 修改点：`src/midi/paths.rs` `BendPath::bend()` / `get_linear_bend()` 等，在 t≤epsilon（如 1e-9）时返回 start_bend；或对 `(stop_time-start_time)` 做下限保护。
- 复现步骤草案：
  1. DAW 中新建 MIDI 轨，加载 DeepGliss → Vital（MPE synth）。
  2. 实时演奏两个不同和弦切换，监听输出。
  3. 期望（修复前）：切换瞬间出现低频"噗"声/大幅负弯音。
  4. 期望（修复后）：切换平滑，无爆音；录制 automation 回放本就无爆音（对照）。

### 候选 C · issue #4（Step 路径最后一步丢失）
- 目标：确保 Step 路径的最后一步弯音送达 DAW。
- 修改点：`src/midi/paths.rs` `get_step_bend()`，将 steps 在时间轴前移 epsilon，或在 t≥1-ε 时 clamp n_steps=periods。
- 复现步骤草案：
  1. 设置弯音路径为 Step，periods=2。
  2. 录制一段两和弦切换的 automation，回放。
  3. 期望（修复前）：最终目标音高未到达（少一步）。
  4. 期望（修复后）：最终弯音到达 target_bend。

## 8. 风险与未完成

- 未实机复现 #19/#23/#21/#27/#15/#18（无对应宿主/平台环境），根因多为作者 comment 推断，需在宿主矩阵中确认。
- #18（Apple Silicon）需要交叉编译环境，不在本轮范围。
- 所有修复均应在独立 fork 仓库（GPLv3）中提交 PR，不混入 hermes 主仓库（许可红线）。
- 本文件为调研证据，不包含代码改动。
