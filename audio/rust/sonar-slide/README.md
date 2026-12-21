# sonar-slide-note

一个面向 SONAR 的滑音（Slide / Portamento）MIDI 辅助工具：导入 MIDI → 给音符标注滑音 → 导出带 Pitch Bend 的 MIDI，再放进 SONAR 里使用。

当前是 **Track A MVP**：只处理“单音滑音 + 逐音符标注”，不做音频渲染，也不改原 MIDI 的控制器数据。

## 功能

- 导入标准 MIDI 文件（SMF），解析音符、通道、力度、时间以及常见控制器/元数据。
- 在界面里给选中的音符添加滑音：目标音高、滑音时长（tick）、曲线类型。
- 导出新的 MIDI 文件：默认保留原始轨道，并把生成的弯音事件写到单独的 `SlidePB` 轨道（推荐）；也可选“并入原轨道（兼容）”模式。
- 导出前检查：冲突/非法参数等错误会阻止导出；RPN/合并模式等风险项会作为警告提示，可确认后继续导出。

## 运行与构建

需要 Rust 稳定版（建议 1.80+）。

```powershell
# 开发运行
cargo run -p slide-app

# 测试
cargo test --workspace

# 发布构建
cargo build --release -p slide-app
```

发布后的可执行文件在 `target/release/slide-app.exe`。也可以用根目录的脚本构建并复制到 `dist/`：

```powershell
powershell -ExecutionPolicy Bypass -File .\build-release.ps1
```

Windows 构建脚本会确保 `dist/config/presets.toml` 一并复制过去；程序会优先读取可执行文件旁边的 `config/presets.toml`。

## SONAR 使用流程

1. **准备源 MIDI**：在 SONAR 里把需要滑音的旋律导出为 MIDI 文件。
2. **导入工具**：在工具中打开该 MIDI，检查音符列表和通道是否正确。
3. **标注滑音**：为需要的音符设置目标音高、时长、曲线；注意同通道同一时段只能有一个滑音，否则会报冲突。
4. **设置 Bend Range**：在工具的设置/预设里填 `Bend Range`，必须和 SONAR 里对应合成器的 Pitch Bend Range 一致。常见值是 12st，窄范围预设是 2st。
5. **导出 MIDI**：默认导出为“单独 SlidePB 轨道”；如目标工作流需要，也可切换为“并入原轨道（兼容）”。导出前若有错误会阻止导出；若仅有警告可确认后继续。
6. **导入 SONAR**：把导出的 MIDI 导入 SONAR。
7. **路由**：若使用单独 `SlidePB` 轨道，把该轨道路由到与原始旋律相同的乐器/通道；若使用并入模式，确认原轨道通道与乐器一致。
8. **检查音色**：确认该合成器接收 Pitch Bend，且 Bend Range 与工具设置一致；不一致会导致音高偏移过大或过小。

## 导出校验：什么情况会失败 / 什么情况只警告

导出前会先跑 `validate_export` / `validate_export_with_options`。**只要有任意 Error 就整份拒绝导出**（`export_smf*` 返回错误，不写文件）；只有 Warning 时可以确认后继续导出，Warning 会同时出现在 `ExportReport.warnings` 里。

### 会阻止导出的错误（Error）

- **时间格式非法**：`timing` 不是 Metrical，或 SMPTE `fps` 不在 24/25/29/30 内 → `Invalid timing: Unsupported SMPTE fps: ...`。
- **tick 跨度超过 SMF VLQ 上限**：同一轨道相邻事件 delta > `0x0FFF_FFFF`（268435455 ticks）→ `MIDI delta too large for VLQ/u28 ...`。
- **Bend Range 非法**：`bend_range_semitones <= 0` → `Bend range must be > 0`。
- **滑音时长为 0**：`duration_ticks == 0` → `Slide duration must be > 0`。
- **目标音高越界**：目标与源音高差 `Δ > Bend Range`（容差 0.001 半音）→ `Target exceeds bend range ...`；`target_pitch > 127` → `Target pitch out of range`。
- **滑音引用了不存在的音符**：`source_note_id` 不在音符列表里 → `Slide references missing note id ...`。
- **同通道冲突**：同一通道上其他音符与滑音/回中窗口重叠（窗口从源音符起点到 `recenter_tick = max(start + duration + 1, note.end)`，闭区间判断起点）→ `Channel conflict ...`。
- **已有 Pitch Bend 冲突**：同通道源轨道上在 `[start_tick, start_tick + max(duration, 1) + 1]` 内已有 Pitch Bend → `PitchBend conflict ...`。
- **已有 RPN/data-entry 冲突**：同通道在上述窗口内已有 CC 6/38/98/99/100/101（Data Entry、RPN/NRPN 选择）→ `RPN conflict ...`。即使 `send_rpn = true` 只是警告，这类冲突仍然是硬错误。
- 单独轨道模式与并入原轨道模式的错误判定相同；并入模式不会绕过上面任何 Error。

### 只警告、不阻止导出（Warning，需用户确认）

- **`send_rpn = true` 且存在滑音**：提示会写入 Pitch Bend Sensitivity RPN，要求确认 SONAR 乐器 Bend Range 一致 → `RPN (Pitch Bend Sensitivity) will be written; ...`。
- **`send_rpn = true` + 并入原轨道模式 + 存在滑音**：额外警告 RPN 可能与已有控制器自动化冲突 → `RPN is merged into source track(s); ...`。
- **并入原轨道模式且存在滑音**：提示 PB/RPN 会插入源轨道、不会删除已有事件，建议备份 → `Merge mode inserts PB/RPN into source tracks ...`。
- `slides` 为空时不会产生上述 RPN/并入模式警告。

### 参数边界行为

- **时长为 0**：直接报错；不会生成任何弯音点。
- **滑音超长**（`duration_ticks` 大于音符剩余长度或跨小节）：不会按音符结束或小节线截断，仍按 tick 生成到 `start_tick + duration_ticks`，终点后 1 tick 才回中，并延长同通道冲突窗口；跨小节只取决于 PPQ/tick，与拍号无关。请确保滑音结束落在目标音符时值内。
- **通道复用**：同通道后续音符起点必须 **大于** 上一滑音的 `recenter_tick` 才不冲突；起点恰好等于 `recenter_tick` 也算冲突。不同通道的 Pitch Bend/RPN 互不影响，不会互相报冲突。

## 已知限制

- **Pitch Bend 是通道级的**：一个 MIDI 通道同一时刻只能有一个弯音值。工具会阻止同通道重叠音符的滑音，但无法让同通道多个音同时滑到不同目标。
- **冲突会阻止导出**：同通道其他音符与滑音/回中窗口重叠、已有 Pitch Bend、已有 RPN/data-entry 控制器（CC 6/38/98/99/100/101）在滑音窗口内都会报错并阻止导出。RPN/data-entry 冲突检测窗口只覆盖 `start_tick .. start_tick + duration + 1`（不含滑音结束后到音符结束的回中尾段）；落在尾段的已有控制器不会触发 RPN conflict，需在 SONAR 里自行确认。
- **警告需确认**：如写入 RPN、使用并入原轨道模式等，会显示警告；可确认后导出。
- **滑音时长边界**：`duration_ticks == 0` 会被校验拒绝；超长（超过音符结束或跨小节）不会被自动裁剪，会延后回中并扩大同通道冲突窗口，详见上面“导出校验”一节。
- **RPN 可选但未充分实测**：`send_rpn` 会写入 Pitch Bend Sensitivity 的 RPN（含 RPN Null 关闭序列），但不同合成器/插件表现可能不同；建议先在目标 SONAR 乐器上验证。
- **未知 Meta 事件**：会尽量按原始 kind 字节保留，但对所有厂商/非标准事件的兼容性尚未逐一验证。
- **时间单位**：以 tick 为单位生成弯音点；导出依赖原始 PPQ/SMPTE 设置，异常时间格式可能无法导出。

## 项目结构

```text
sonar-slide-note/
├── Cargo.toml               # workspace 配置
├── README.md
├── build-release.ps1        # Windows 发布构建/复制脚本
├── config/
│   └── presets.toml         # 内置预设模板
├── crates/
│   ├── slide-core/          # 核心算法：曲线、弯音点生成、校验、冲突检测
│   ├── slide-midi/          # MIDI 导入/导出与原始事件保留
│   └── slide-app/           # egui/eframe 桌面界面
├── tests/                   # 跨 crate 集成测试（roundtrip / pitch bend / slide generation）
│   ├── Cargo.toml
│   ├── midi_roundtrip.rs
│   ├── pitch_bend.rs
│   ├── slide_generation.rs
│   ├── p1_export.rs
│   └── edge_cases.rs        # 0/超长时长、跨小节、通道复用、RPN/并入警告、校验错误路径
└── installer/               # 发布包占位说明
```

## 测试范围

`cargo test --workspace` 会同时运行各 crate 单元测试和 `tests/` 下的集成测试，覆盖：

- MIDI 导入/导出往返：音符、PPQ/timing、程序号、CC、Aftertouch、Channel Aftertouch、Pitch Bend、Tempo、拍号、轨道名、未知 Meta。
- 弯音计算：12st 范围内 +2 半音的起点/中点/终点值、音符结束回中、同 tick/同通道合并。
- 滑音生成：冲突拒绝、点数与顺序、已有 Pitch Bend / RPN 冲突时导出失败。
- P1 导出：track_index/track_names 保留、导出模式（单独轨道/并入原轨道）、RPN close 序列、结构化 warning/error 校验。
- 边界与错误路径（`tests/edge_cases.rs`）：滑音时长为 0 拒绝、超长/跨小节连续性、同通道复用与冲突边界、不同通道互不冲突、RPN 与并入模式警告矩阵、已有 RPN/data-entry 硬错误、非法 Bend Range/缺失音符/非法 MIDI 字节。
