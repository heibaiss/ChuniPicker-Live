# ChuniPicker-Live

[ChuniPicker](https://github.com/heibaiss/ChuniPicker) 的外置 B 站直播弹幕点歌桥接程序（Rust 编写，编译为独立 `.exe`），支持多种直播间接入方式、严格匹配（原版曲名 / 别名 / ID）、指定难度与 WORLD'S END（彩谱）点歌、单人/全局点歌间隔、8 首点歌歌单、`PgUp`/`PgDn` 全局切歌快捷键、可编辑规则与实时居中反馈横幅（超长自动滚动）、Web 控制台以及无背景四宫格 OBS 歌单源。

## 快速使用

1. 复制 `config.example.toml` 为 `config.toml`，或启动后直接在网页控制台配置。
2. 在控制台「B 站直播连接设置」中选择直播间接入方式：
   - **从 BLCdanmu 拉取**：连接本地运行的 `BLCdanmu` / `blivechat`（默认 `http://127.0.0.1:12450`，支持使用主播身份码或房间号拉取弹幕与 SC）。
   - **房间号直连**
   - **B 站 OpenLive（官方开放平台）**
3. 启动游戏并确保 `ChuniPicker.dll` 正常运行（默认 `127.0.0.1:18080`）。
4. 运行 `chuni-picker-live.exe`，打开 `http://127.0.0.1:18088/` 管理歌单、调整冷却间隔与规则横幅（支持 `PgUp`/`PgDn` 切歌，点歌时可附加难度如 `红`/`紫`/`黑`/`彩`）。
5. 在 OBS 中添加「浏览器源」，地址填写 `http://127.0.0.1:18088/obs`（支持参数 `?compact=1`、`?banner=top|bottom|off`）。

## 编译发布版

```bat
build.bat
```

将在 `dist\` 目录生成 `chuni-picker-live.exe`。

## 安全与隐私提示

- 程序会在本地 `config.toml` 中以**明文**保存你在控制台填写的配置（包含直播间房间号、主播身份码、可选的浏览器 Cookie 及 OpenLive 密钥等）。
- 上述凭据仅保存在本机，并仅用于连接你所配置的本地 `BLCdanmu` 或 B 站官方接口，不会上传至任何第三方服务器。
- 请妥善保管本地 `config.toml`，**切勿将其上传至公开仓库、打包分享，或在直播画面中直接展示**。

## AI 生成说明

本项目代码、文档与调试主要由 AI 编程工具辅助生成。使用前建议自行查看源码并评估风险。

## 声明

本项目与 BLCdanmu / blivechat、Bilibili 及 SEGA 无关联。
