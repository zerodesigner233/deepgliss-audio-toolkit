# Installer / 发布包

当前 MVP 还没有制作 Windows 安装程序（MSI/NSIS）。

发布方式：

1. 在项目根目录运行：

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build-release.ps1
   ```

2. 脚本会：
   - `cargo build --release -p slide-app`
   - 把可执行文件和 `config/`、`README.md` 复制到 `dist/`

3. 分发时把 `dist/` 整个目录压缩即可；程序会优先读取可执行文件旁边的 `config/presets.toml`。

后续可以考虑：用 WiX/NSIS/Inno Setup 打包成安装程序，添加开始菜单快捷方式和卸载入口。
