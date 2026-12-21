# audio/rust —— 音频线 Rust 单 workspace（sonar-slide + chordglide + hermes-midi）

**状态：已抽取 `hermes-midi` 公共 crate（AU-02），`cargo test` 通过（40 tests，含 hermes-midi 新增 4 条集成测试）。**

```
audio/rust/
  Cargo.toml                  # workspace：hermes-midi / slide-core / slide-midi / slide-app / slide-integration-tests / cg-core / cg-plugin
  .cargo/config.toml          # target-dir = D:/Hermes/tmp/hermes-rust-target（产物不落仓库）
  crates/
    hermes-midi/              # 公共 crate：Pitch Bend 0–16383/中心 8192、S 曲线、音符配对、SMF 读写辅助（default feature: smf）
  sonar-slide/                # 原 D:/xiangmu/sonar-slide-note：SONAR 滑音 MIDI 辅助工具（egui 0.29）
    crates/slide-core/        # 滑音规则与曲线校验
    crates/slide-midi/        # 依赖 hermes-midi（smf feature），re-export MidiTiming/Raw* 类型
    crates/slide-app/         # GUI（未动）
    tests/                    # slide-integration-tests
  chordglide/                 # 原 D:/xiangmu/chordglide-mvp：S 曲线和弦滑音 VST（nice-plug + egui 0.37）
    crates/cg-core/           # 依赖 hermes-midi（default-features = false），re-export glide_pb14/glide_pb_norm/pb14_to_norm/smoothstep
    crates/cg-plugin/         # VST3/GUI（未动）
```

模块依赖图：

```text
  slide-app ──► slide-midi ──► hermes-midi (features = ["smf"])
      │              │              ▲
      └────► slide-core             │
                                    │ (default-features = false)
  cg-plugin ──► cg-core ────────────┘
```

验证命令（离线可跑，跳过 GUI crate）：
```bash
cargo test --offline -p slide-core -p slide-midi -p cg-core -p slide-integration-tests -p hermes-midi
```

注：`slide-core` 未在本任务内改动；其 `bend_value_14` 采用 `8192 + (delta / range) * 8192` 口径，而 `hermes-midi::pb14_from_norm_offset` / `cg-core::glide_pb14` 采用 `(0.5 + 0.5 * (offset / range)) * 16383` 口径。`hermes-midi` 已同时提供 `pb14_from_semitones` 与 `smootherstep`，后续如需合并 `slide-core` 可直接切换。
