# AutoBangumi Rust

基于 RSS 的自动追番、下载与媒体文件整理工具。后端使用 Rust，WebUI 使用 Vue，另提供 macOS 菜单栏启动器。

本项目独立维护，源自 [AutoBangumi](https://github.com/EstrellaXD/Auto_Bangumi) 的 Rust 迁移工作。原项目版权及 MIT 许可证保留于 [LICENSE](LICENSE)。

## 开发

```sh
cd webui
pnpm install --frozen-lockfile
pnpm test:build
pnpm build
cd ../backend
cargo test --locked
```

macOS 打包入口为 `packaging/build-macos-app.sh`，容器构建使用 `Dockerfile.rust`。

运行数据、个人配置和构建产物不纳入版本控制。请按需配置下载器及 RSS。
