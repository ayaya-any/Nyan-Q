# JavaScript 配置覆写系统

适用范围：Nyan-Q 0.3.x、Clash / Mihomo YAML 配置。

Nyan-Q 在 Rust 进程内使用 QuickJS 执行 JavaScript 覆写脚本。脚本只能操作当前订阅的
配置对象，不能访问文件、网络、进程或环境变量。配置完成脚本处理后，还会经过结构校验、
`mihomo -t` 校验和原子提交，失败不会覆盖上一份有效运行时配置。

| 脚本列表 | 脚本编辑器 | 测试与差异 |
|:---:|:---:|:---:|
| ![脚本列表](screenshots/scripts.png) | ![脚本编辑器](screenshots/script-editor.png) | ![脚本测试](screenshots/script-test.png) |

## 架构

| 项目 | 实现 |
| --- | --- |
| UI | Rust + GPUI Kit，脚本页面位于 `apps/nyanq-app/src/scripts/` |
| 配置存储 | `crates/nyanq-core/src/profile_store.rs`，`profiles/catalog.json` + YAML 文件 |
| YAML DOM / diff | `crates/nyanq-core/src/yaml_doc.rs`，顺序保持、未知字段保留、锚点与合并键处理 |
| 客户端字段 | `crates/nyanq-core/src/runtime_config.rs`，在脚本前后重新应用应用管理字段 |
| JS 引擎 | `crates/nyanq-scripting/src/engine.rs`，QuickJS-ng / `rquickjs` |
| 脚本流水线 | `crates/nyanq-scripting/src/pipeline.rs`，多脚本顺序、schema 校验、`mihomo -t`、原子提交 |
| 脚本仓库 | `crates/nyanq-scripting/src/repository.rs`，版本、绑定、完整性哈希、自动更新元数据 |
| 远程下载 | `crates/nyanq-scripting/src/downloader.rs`，HTTPS/回环 HTTP、ETag、Last-Modified、重定向检查 |
| 应用编排 | `apps/nyanq-app/src/state.rs`，启动、热重载、远程更新回滚和 UI 日志 |

## 数据目录

```text
%LOCALAPPDATA%\Nyan-Q\scripts\
  catalog.json
  files\script-<id>.js
  versions\<id>\<version-id>.js
  script.log
```

便携模式或自定义数据目录会使用对应的 `data\scripts` / `NYANQ_DATA_DIR` 路径。

`catalog.json` 当前版本为 `1`，字段使用 snake_case：

```json
{
  "version": 1,
  "settings": {
    "timeout_ms": 10000,
    "memory_limit_mb": 256,
    "stop_on_error": true,
    "auto_update_enabled": false,
    "log_retention": 1000
  },
  "scripts": [
    {
      "id": "stable-id",
      "name": "规则整理",
      "description": "",
      "kind": "local",
      "source_path": "",
      "url": "",
      "file_name": "script-stable-id.js",
      "enabled": true,
      "order": 10,
      "auto_update": false,
      "update_interval_hours": 24,
      "etag": "",
      "last_modified": "",
      "client_sha256": "<当前内容 SHA-256>",
      "expected_sha256": "",
      "trusted": true,
      "last_error": "",
      "created_at": "2026-12-10T12:00:00Z",
      "updated_at": "2026-12-10T12:00:00Z",
      "last_checked_at": null,
      "versions": [
        {
          "id": "20261210-120000-abcd1234",
          "sha256": "<版本 SHA-256>",
          "size": 1234,
          "saved_at": "2026-12-10T12:00:00Z",
          "source_url": "",
          "note": "初始版本",
          "current": true
        }
      ]
    }
  ],
  "bindings": [
    { "script_id": "stable-id", "profile_id": "*", "enabled": true }
  ]
}
```

从 0.2.x 升级时，安装器会通过 `nyanq-migrate.exe` 把旧的 `scripts.json` 转换为该格式，
详见 [0.3.x 数据迁移](migration-0.3.md)。

## 绑定与执行顺序

- `profile_id == "*"` 表示全局脚本。
- 全局脚本默认对所有订阅生效；某个订阅的排除绑定使用 `enabled=false`。
- 全局关闭时，`enabled=true` 的订阅绑定表示该订阅专属脚本。
- 全局脚本先执行，订阅脚本后执行；两组内部按 `order`、名称、稳定 ID 排序。
- 删除订阅时清理对应绑定，脚本本身和历史版本保留。

## 配置处理流程

```text
原始订阅 YAML
    │
    ▼
RuntimeConfig::build()             应用 Nyan-Q 管理字段，生成脚本前基线
    │
    ▼
YamlDocument::parse()              顺序保持、未知字段保留、锚点/合并键处理
    │
    ▼
全局脚本（按顺序）
    │
    ▼
订阅专属脚本（按顺序）
    │
    ▼
YamlDocument::dump()
    │
    ▼
RuntimeConfig::build()             再次强制端口、控制器、secret、TUN 等管理字段
    │
    ▼
顶层结构与字段类型校验
    │
    ▼
mihomo -t                          候选配置文件校验
    │
    ▼
原子提交 runtime/config.yaml
    │
    ▼
启动 Mihomo 或 REST 热重载
```

关键约束：

1. 原始订阅与最终运行配置分开存储；脚本不会覆盖 `profiles/` 中的原始 YAML。
2. `mixed-port`、`external-controller`、`secret`、TUN 基础开关、DNS 劫持基础项等
   由 Nyan-Q 最终重新应用，脚本不能劫持控制面。
3. `stop_on_error=true` 时任一脚本失败即终止；关闭后失败脚本会被跳过，其余结果仍必须
   通过结构和 `mihomo -t` 校验。
4. 校验失败不提交候选配置，上一份有效运行时文件保持不变。
5. JavaScript 在专用工作线程执行，每次脚本创建独立 QuickJS Runtime/Context。

## 执行引擎与限制

- 引擎：QuickJS-ng，通过 `rquickjs` 静态链接，无 Node.js 或外部进程。
- 入口：`main(config, profileName)`，支持同步函数和返回 Promise 的 `async main`。
- 默认限制：10 秒超时、256 MB QuickJS 堆内存、最多 1000 条日志、最终配置最多 64 MB。
- 超时和用户取消通过 QuickJS interrupt handler 中断执行，不依赖强杀线程。
- 返回值必须可转换为 JSON 兼容对象；函数、Symbol、BigInt、NaN/Infinity、循环引用和
  非普通对象会被拒绝，并返回字段路径错误。
- `console.log/info/warn/error/debug/trace` 仅收集日志，不暴露宿主能力。
- 脚本文件上限为 512 KiB，历史版本默认保留 10 个。
- 脚本运行时没有文件、网络、进程、环境变量、`require`、`std`、`os` 或 Qt 对象访问。

## 信任、完整性与自动更新

- 本地脚本直接使用当前内容哈希。
- 远程脚本记录 `client_sha256` 与可选 `expected_sha256`；固定哈希不匹配时拒绝执行。
- 远程地址只允许 HTTPS，或 `localhost` / `127.0.0.1` / `::1` 的 HTTP 开发地址。
- 支持 ETag、Last-Modified、304 响应和最多 5 次重定向；重定向后会重新检查 URL 安全规则。
- 远程更新提交后，如果第一次配置生成失败，应用会自动回滚到更新前版本；
  如果用户在更新后已经编辑过脚本，则不会覆盖新的本地版本。
- 版本内容、当前内容和 `catalog.json` 分开原子写入，提交失败会恢复目录状态。

## 测试与验证

```powershell
cargo test -p nyanq-scripting --locked
cargo test -p nyanq-lang --locked
cargo test --workspace --locked
```

覆盖范围包括：

- 脚本语法诊断、`main` 入口、补全与格式化；
- 同步/异步 `main`、Promise 排空、超时、取消和内存限制；
- 非法返回值、循环引用、稀疏数组、超大配置和宿主 API 隔离；
- 脚本版本、绑定、远程更新、完整性哈希、回滚和原子目录提交；
- YAML 顺序保持、锚点/合并键、schema 校验与 `mihomo -t`；
- `--smoke-test` 使用真实 Mihomo 内核验证脚本生成配置、规则生效、热重载和优雅退出。

## 使用流程

1. 在 **脚本** 页新建或导入 JavaScript。
2. 编辑 `main(config, profileName)`，支持诊断、补全、查找替换、格式化和历史回滚。
3. 保存后选择全局或按订阅关联。
4. 在测试/差异视图选择订阅，查看执行前后 YAML、console 日志、错误堆栈和差异。
5. 运行中的内核会在保存、启停、排序或绑定变化后重新生成配置并热重载。

## 已知限制

- QuickJS 在 Nyan-Q 进程内运行，是引擎级隔离，不是操作系统沙箱；只应导入可信脚本。
- 脚本生效后的 YAML 会重新序列化，原订阅注释和自定义排版不会保留；字段、值、顺序和
  未知扩展键会保留。
- 需要按域名绕过 TUN 时应使用 `DIRECT` 规则；`route-exclude-address` 仅接受 IP/CIDR。
- 当前界面仅提供中文。
