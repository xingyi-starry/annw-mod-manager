# ANNW Mod Manager

用于 Tactical Annihilation 的 Windows 桌面 Mod 管理器。它是按需运行的离线包管理器，不是常驻服务、游戏启动器或 Mod 制作 IDE。

> 当前为开发版本。正式公开目录需要先配置维护者签名密钥和客户端正式公钥；仓库内测试密钥不能建立生产信任。

## 功能

- 从 Steam 注册表、库清单及 AppID `3345550` 的 ACF 有限发现游戏，也支持手动选择 `AnnW.exe` 所在目录。
- 从经过 minisign 签名的元数据目录浏览、安装、升级及卸载 Mod。
- SemVer 单向依赖、冲突声明，以及独立 BepInEx 运行时管理。
- 整包和逐文件 SHA-256、Steam/本地兼容警告、内容寻址下载缓存与静态制品镜像。
- 基于安装账本的本地识别、健康检查、冲突提示、备份、事务回滚与干净卸载。
- 严格匹配后自动登记手工安装的 Mod，不因识别而移动或改写游戏文件。
- 简体中文和英语。

浏览列表可直接安装或更新，也支持多选后批量安装 / 更新；默认选最新稳定版，详情页用于查看说明和选择其他版本。没有文件冲突时直接执行，出现冲突时才确认备份并覆盖。必需依赖自动补齐；安装依赖不会引入反向依赖方。

在“已安装 → BepInEx 运行时”中选择可信版本即可安装或修复，也可以单独卸载运行时。游戏目录无需预装 BepInEx；卸载运行时会保留 Mod 和配置，重新安装后才能加载。完整匹配可信清单的手动安装会自动接管；未知或修改过的安装需先安装可信版本，并确认冲突备份。

首版不包含多 Profile、运行时热启停、锁定文件分享、账号、付费、Mod 间联机同步或客户端静默自更新。

## 工作区

```text
apps/desktop/       Tauri 2 + React + TypeScript 客户端
crates/local/       Steam 发现、本地状态、下载缓存及文件事务
docs/               客户端架构、安全与发布说明
```

共用 Rust 核心位于独立的 [`annw-mod-schema`](https://github.com/xingyi-starry/annw-mod-schema)，以固定 Git 提交引用。CLI、元数据、作者/维护者开发文档和配套 Skills 位于 [`annw-mod-meta`](https://github.com/xingyi-starry/annw-mod-meta)，不包含大体积二进制。

## 开发

需要 Rust 1.100.1 或更新版本、Node.js 22.19 或更新版本、pnpm 9，以及 Tauri 2 的 [Windows 前置组件](https://v2.tauri.app/start/prerequisites/)。

```powershell
pnpm install
cargo test --workspace
pnpm --dir apps/desktop test
pnpm --dir apps/desktop build
```

启动纯前端 mock 开发页：

```powershell
pnpm --dir apps/desktop dev
```

启动实际桌面客户端：

```powershell
pnpm dev
```

构建 NSIS 发布包：

```powershell
pnpm build:desktop
```

命令检查和格式化：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
pnpm lint
```

本项目通过 `rust-toolchain.toml` 使用 Tauri 推荐的 Windows MSVC 目标，不依赖机器上的旧 MinGW。若缺少 C++ 工具，请安装 Visual Studio 2022 Build Tools 的“使用 C++ 的桌面开发”工作负载；这不改变用户的全局 Rust 默认工具链。

在交互式 Windows 会话中，可用 `pnpm test:rust` 运行同样完整的 Rust 测试。该入口在当前进程中导入 Visual Studio C++ 环境，并禁止构建进程及其子进程弹出系统错误对话框。终端错误、退出码和机器可读测试结果都保留，不修改全局 Windows 错误报告设置或 Visual Studio 系统配置。

## 安全边界

- 普通 Mod 只能部署到允许的 BepInEx 子目录，不能覆盖 BepInEx 核心或修改原版游戏文件。
- 不信任 API Host。镜像是否可信由签名索引、固定公钥和内容哈希证明，而不是由域名证明。
- SHA-256 只验证内容，不替代元数据签名。测试密钥与正式密钥严格分开。
- 所有部署先验包、备份，再事务式提交；不主动检测游戏进程，文件占用等错误会导致失败和回滚。
- 游戏或运行时版本不兼容只警告，不阻止安装；风险必须清楚显示在操作计划中。

详见 [架构](docs/architecture.md)、[元数据](https://github.com/xingyi-starry/annw-mod-meta/blob/main/docs/metadata.md)、[安全模型](docs/security.md) 和 [镜像规范](https://github.com/xingyi-starry/annw-mod-meta/blob/main/docs/mirroring.md)。

## 许可

代码与 Schema 使用 [MIT](LICENSE)。元数据仓库的目录数据使用 CC0-1.0；每个 Mod 的本体许可由其清单单独声明。
