# 选择性内容寻址镜像

## 不是 GitHub 反向代理

镜像只复制已被 `annw-mod-meta` 收录并签名的具体 ZIP，不代理任意 GitHub URL。不同作者使用不同仓库和 Release 文件名不影响客户端；归档身份由 SHA-256 而不是作者域名决定。

## 静态布局

一个兼容 Host 可以提供以下路径：

```text
/v1/index.json
/v1/index.json.minisig
/v1/manifests/<mod_id>/<version>.json
/v1/artifacts/sha256/<lowercase-archive-sha256>
```

索引和签名应允许及时重新验证；制品字节不可变，可使用长期 immutable 缓存。版本清单不可变，但其 URL 及 SHA-256 已由签名索引固定。

默认 GitHub 来源不必实现制品路径，直接使用签名清单中的作者 Release URL。

## 同步

维护者使用 `annw-mod-tool mirror sync` 读取已签名索引和清单：

1. 下载清单中的原始制品。
2. 校验整包和每个归档内载荷文件，只有全部通过才视为可镜像。
3. 复制索引、签名、版本清单到对应静态路径。
4. 以原始 ZIP 字节写入 `artifacts/sha256/<hash>`，不重压缩、不改 ZIP 文件名。
5. 输出普通目录；再用维护者已有的 R2/S3/Nginx 部署工具发布，不在 CLI 内绑定某一家云厂商。

## 客户端候选与回退

设置自定义 API Host 后，某个包的候选顺序为：

```text
{api_host}/v1/artifacts/sha256/{archive_sha256}
{signed_manifest.artifact.urls[0]}
{signed_manifest.artifact.urls[1]}
...
```

网络失败、404/5xx、大小或哈希不符都会丢弃该候选的临时文件并尝试下一路。每个候选始终使用同一个已签名大小和 SHA-256，因此回退不会降低完整性要求。全部失败才报告下载失败。

成功文件缓存到本地 `cache/artifacts/sha256/<hash>`。安装同一内容时不依赖 URL 或文件名再次命中。

## 运维建议

- 制品对象只允许 CI/镜像维护身份写入，公开访问只读。
- 不根据任意用户提供的 URL 启动同步；只处理已签名索引可达的清单。
- 对同步大小、源站限流和失败重试设置上限。
- 定期对在线对象做 SHA-256 抽查。哈希不合法的对象应从镜像移除，而不是修改清单迁就它。
