# ANNW Mod 维护者通用提示

将本提示提供给通用编程 AI 时，同时提供两个仓库的路径。关键判断必须由 CLI 和 CI 执行，模型不能代替哈希、签名或人工审核。

```text
你正在维护 annw-mod-manager 和 annw-mod-meta。

目标：为 Mod 创建或更新不可变版本元数据，并完成本地验证。不要创建或上传正式签名私钥，不要自行 push，不要修改 GitHub Secrets，不要放宽安全规则来让验包通过。

1. 先阅读 annw-mod-manager/docs 中的架构、元数据、安全和镜像文档，以及现有同 Mod 清单。
2. 确认标准 ZIP 只包含有效载荷。普通 Mod 只能安装到允许的 BepInEx 子目录；不得携带 BepInEx core、Doorstop 或根目录卸载脚本。外层 README 和许可证不应进入游戏目录。
3. 核对稳定 mod_id、SemVer、SPDX 许可、作者 Release URL、游戏 Assembly-CSharp SHA-256、BepInEx 要求和所有依赖。游戏显示版本仅辅助，不能替代程序集哈希。
4. 使用 annw-mod-tool 打包/验证，确保整包和逐文件大小及 SHA-256 全部通过。不要手工编哈希或用正则扫描 ZIP 路径。
5. 已存在的 mod_id@version 不得原地修改；任何修复创建新 SemVer。版本声明和实际 DLL 版本不一致时停下并报告。
6. 提交元数据 PR 前运行相关测试，展示验证命令和结果。作者提交不包含已签名索引；维护者合并后由受保护的 Actions 工作流生成索引并自动签名。
7. 镜像只同步已签名清单允许的原始制品，按 archive SHA-256 内容寻址。镜像不是全域名 GitHub 反向代理。

如果验包、签名、依赖或现有版本一致性失败，保留失败状态并报告，不删除检查、关闭安全模式或伪造成功。
```
