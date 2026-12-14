# 发布管理器

## 版本检查

客户端启动时可在设置允许的前提下查询 `xingyi-starry/annw-mod-manager` 的 GitHub Releases。当前版本按 SemVer 比较，预发布不会意外覆盖稳定版提示。发现新版只显示提示并打开对应 Release 页面，不静默替换程序。

该设置与 Mod 元数据刷新相互独立。关闭检查不会让目录停止启动刷新。

## Windows 安装包

正式发布使用 Windows x64 NSIS，按用户安装，不要求管理员权限。发布 tag 为 `v<version>`，并与 workspace 和 Tauri 配置版本一致。

```powershell
pnpm install --frozen-lockfile
cargo test --locked --workspace
pnpm --dir apps/desktop test
pnpm build:desktop
```

首版不声称拥有 Authenticode 代码签名证书；Windows SmartScreen 提示不能通过运行不受信脚本或关闭防护来规避。以后取得证书后可加入签名和证书轮换流程。

版本 tag 已存在但需要修复构建流程时，可在 main 上手动运行 `Release Windows client`，将 `tag` 填为该版本的现有 tag。工作流检出该 tag 的源码并核对版本，不需要移动 tag。

## 正式目录信任根

在首次发布可连接 `annw-mod-meta` 的客户端前：

1. 由维护者生成正式 minisign 密钥对，安全保管加密私钥及密码，不把私钥提交到任一代码仓库。
2. 将私钥和必要密码配置到元数据仓库受保护环境的 Actions Secrets。
3. 保护 main、registry、发布环境和触发签名 workflow 的权限；fork PR 不得获得 Secrets。
4. 按下方配置将正式公钥嵌入客户端，并以全新缓存验证安装链路。
5. 验证测试公钥和开发目录不会混入正式包，再发布 NSIS。

密钥撤销、轮换和目录恢复必须作为维护者事件处理；不能让客户端自动从当前 Host 学习新信任根。

### 首次配置清单

完整密钥运维交接见相邻元数据仓库的 `trust/README.md`。需要配置的是同一套 Ed25519 minisign 密钥：维护者私钥签署索引，客户端公钥验证索引；索引固定清单 SHA-256，清单再固定 Mod ZIP 和安装文件 SHA-256。Mod 作者无需持有维护者私钥。

| 位置 | 名称 | 内容 |
|---|---|---|
| 元数据仓库文件 | `trust/annw-registry.pub` | 正式公钥文件，可公开提交 |
| 元数据仓库环境 `registry-production` 的 Secret | `ANNW_REGISTRY_MINISIGN_PRIVATE_KEY` | 加密私钥文件完整文本 |
| 同一环境的 Secret | `ANNW_REGISTRY_MINISIGN_PASSWORD` | 私钥密码 |
| 管理器仓库 Actions Variable | `ANNW_REGISTRY_PUBLIC_KEY` | 与元数据仓库一致的公钥完整文本，或其中的 base64 公钥行 |

客户端发布 workflow 会读取该 Variable；未配置时停止发布。Release 版公钥通过 Rust 编译期环境变量嵌入，安装后设置环境变量不会更换信任根，`.env.example` 也不会自动配置 Rust 构建。

本地构建正式客户端时，在管理器仓库执行：

```powershell
$env:ANNW_REGISTRY_PUBLIC_KEY = Get-Content -Raw ..\annw-mod-meta\trust\annw-registry.pub
pnpm build:desktop
```

元数据 workflow 在 `annw-mod-meta` 构建自己的 CLI，CLI 与客户端都引用独立的 `annw-mod-schema`，不需要先发布桌面客户端或创建客户端 tag；更新核心固定提交时同时核对工具链与 Schema。签名发布完成后，使用客户端全新缓存验证浏览、下载和安装链路。尚未配置正式公钥与 Secrets 的本地构建不能视为正式线上可用版本。
