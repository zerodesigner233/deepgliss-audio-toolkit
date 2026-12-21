# contrib/deepgliss —— D1 DeepGliss 上游贡献（独立仓库，GPLv3 隔离）

**状态：待调研（AU-05）**

为什么放 `contrib/` 而不是 `services/`：D1 是给第三方 GPLv3 仓库（Rust VST2/MPE，alpha 0.1.x）提 PR，
交付物必须是 **fork 公开仓库 + PR + 基准**，代码不能混进 hermes 主仓库（许可与上游协作纪律）。

本目录只放“过程证据与协作文档”：
```
contrib/deepgliss/
  research.md     # AU-05：open issues 分类（P0 可复现 bug / P1 构建文档 / P2 小 bug / 排除）
  repro/          # 复现脚本、Cakewalk 扫描日志样本、shim 定位过程说明
  FIX_NOTES.md    # issue → fix → 验证 时间线
  PERF_BASELINE.md# 修复前后：空载 CPU / 加载耗时 / PDC 上报 / 缓冲区 64-128-256
  host-matrix.md  # DAW × 版本 × 扫描/加载/MPE
```
本地线索：`D:/Hermes/work/deepgliss_shim/deepgliss_shim.c`（canDo 一律 yes → Cakewalk 判 “NOT a VST plugin”）。
红线：不自称原创、不分发二进制补丁、fork 保留 GPLv3 与 LICENSE。
