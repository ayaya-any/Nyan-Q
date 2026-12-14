# Nyan-Q

<p align="center">
  <img src="docs/screenshots/app-icon.png" width="96" alt="Nyan-Q">
</p>

面向 Windows 的 Clash / Mihomo 桌面客户端，使用 **Rust** 与 **GPUI Kit** 构建原生 GPU 加速桌面界面，通过本机 REST API 与独立 Rust Helper 服务管理 Mihomo 内核。

[下载 Windows x64 版本](https://github.com/ayaya-any/Nyan-Q/releases/latest) · [查看 v0.3.1 更新说明](docs/release-notes/v0.3.1.md)

| 深色主题 | 浅色主题 |
|:---:|:---:|
| ![深色仪表盘](docs/screenshots/dashboard.png) | ![浅色仪表盘](docs/screenshots/dashboard-light.png) |

## 功能

- Mihomo 随应用启动和退出，设置页提供重启入口
- 规则、全局、直连三种代理模式，支持代理组与节点切换、延迟测速
- 仪表盘展示实时流量、内存、网络出口、服务延迟、活动连接和当前配置
- 系统代理、TUN、局域网代理开关；TUN 支持保留订阅/脚本中的 `stack`、`mtu`、
  `strict-route`、`route-exclude-address` 等设置
- TUN 首次启用时安装常驻 Helper 服务，之后无需重启整个应用或重复 UAC
- 连接页同时显示域名和目标 IP，并标注 `DNS 反查` / `fake-ip` 来源
- 导入 Clash / Mihomo YAML 订阅或本地文件（不再自带内置直连配置），支持配额、到期时间、按订阅独立设置自动更新间隔与热重载
- 全窗口 YAML 与 JavaScript 编辑器，统一提供查找替换、未保存保护、一键撤回、名称编辑、滚动侧栏、诊断悬停提示及远程订阅/脚本自动更新调整
- 内置语言插件为 YAML 与 JavaScript 提供语法高亮、语法检查和代码提示，无外部 LSP 进程
- 编辑器支持 `Shift+Alt+F` 一键格式化：YAML 重新整理块结构缩进（保留注释，块标量内容随父级偏移），JavaScript 整理缩进与空行；格式化前会校验不会改变文档语义
- JavaScript 配置覆写：QuickJS 独立沙箱（内存/超时/DAG 与体积限额）、全局/订阅专属脚本、排序、远程脚本更新、历史版本与回滚、按订阅动态预览差异
- 应用内新版本检测与更新：支持自动检查开关、`ETag` 持久化冷启动缓存、本地代理优先与真正直连回退（`NoProxy`）、流式下载、后台线程 `SHA256SUMS.txt` 严格校验、启动后自动清理旧安装包及一键启动安装程序 / 定位便携包，并在设置页与侧边栏提供项目仓库与 Mihomo 内核仓库快捷跳转
- 后台最小化/隐藏托盘自动降频节能，暂停非必要的轮询、内存采样与网络探针，切回前台按冷却策略自动恢复
- 深色 / 浅色 / 跟随系统主题
- 状态感知系统托盘图标（待机 / 规则 / 全局 / 直连 / TUN）、单实例、开机启动、启动时最小化、关闭到托盘

## 构建

环境：

- Windows 10 / 11 x64
- Git（构建安装包时用于应用 Nyan Setup 补丁）
- Rust 工具链（`stable`，`x86_64-pc-windows-msvc`）
- Visual Studio Build Tools / MSVC 链接器

```powershell
.\scripts\fetch-deps.ps1

cargo test --workspace
cargo build --release --workspace
```

可执行文件：

```text
target\release\Nyan-Q.exe
target\release\nyanq-service.exe
target\release\nyanq-migrate.exe
```

不再依赖 Qt 运行时 DLL、`windeployqt` 或 `libyaml` 外部 C 库。制作完整便携包：

```powershell
.\scripts\package.ps1
```

打包脚本会自动从官方来源下载固定版本的 Mihomo 和 Wintun，制作安装包时还会下载
Nyan Setup 源码和 VC++ x64 运行库（均经 SHA-256 校验）。构建脚本会应用
`scripts/installer/` 中的注册表清理补丁并编译安装器。QuickJS-ng（通过 `rquickjs`）、
顺序保持 YAML 解析器（`saphyr-parser`）与编辑器语言插件均为 Cargo 管理的纯 Rust/静态编译依赖，
不依赖 Node.js、Python、Qt 或任何外部 LSP 进程。
`tools/`、`third_party/` 和 `.cache/deps/` 仅作为本地生成目录，不提交到仓库。
重复构建会复用缓存；需要重新下载时运行 `.\scripts\fetch-deps.ps1 -Installer -Force`。

输出：

- `dist\Nyan-Q\`
- `dist\Nyan-Q-0.3.1-win64.zip`

制作简体中文安装包：

```powershell
.\scripts\package.ps1 -Installer
```

输出：

- `dist\Nyan-Q-0.3.1-win64-setup.exe`
- 默认安装到 `%LOCALAPPDATA%\Programs\Nyan-Q`
- 安装时检查 `vcruntime140.dll`，缺失或版本低于 `14.44.35211.0` 时运行随包提供的 VC++ x64 安装程序
- 注册新版本后清理同目录或已失效的旧版卸载记录，保留其他目录中仍可运行的独立副本
- 卸载时清理 Nyan-Q 的卸载信息、登录启动项和关联的启动状态，默认保留 `%LOCALAPPDATA%\Nyan-Q` 中的配置和订阅

安装包由 `nyan-setup.exe pack` 生成。以下命令只解压文件，便于校验归档，不会安装运行库、执行数据迁移或启停 Helper 服务。

```powershell
.\dist\Nyan-Q-0.3.1-win64-setup.exe --extract-to .\dist\installer-verify
```

### 发布

推送 `v*` 标签会触发 GitHub Actions 发布流程：

- 校验标签与 `Cargo.toml` 工作区版本一致
- 构建并测试 Windows x64 版本
- 生成便携包、简体中文安装包和 SHA-256 校验文件
- 自动创建 GitHub Release，并附带构建信息、版本亮点和提交记录

版本亮点可放在 `docs/release-notes/v*.md`，发布脚本会自动合并到中文发布说明中。

## 使用

1. 打开 **配置**，导入远程订阅（可同时设置自动更新间隔）或本地 YAML 文件；导入首个配置后会自动启动 Mihomo 内核。
2. 在 **代理** 页选择代理组和节点。
3. 在仪表盘或设置页开启系统代理；首次开启 TUN 会安装 Helper 服务，之后无需重启应用。
4. 在 **配置** 页点击订阅设置或打开 YAML 编辑器调整配置与自动更新，保存后当前配置会自动热重载。订阅刷新成功后，下载的 YAML 会替换本地文件。
5. 在 **脚本** 页新建或导入 JavaScript，按需关联订阅。脚本会在独立 QuickJS
   上下文中执行，生成的最终配置先经 `mihomo -t` 校验，通过后才加载到内核。
6. 在 **设置 → 关于** 中可开启自动检查更新、手动检测并校验安装新版本，或一键打开 Nyan-Q 项目仓库与 Mihomo 内核仓库。

详细设计、示例和安全边界见
[JavaScript 配置覆写](docs/javascript-overrides.md)。

| 脚本列表 | 脚本编辑器 | 测试与差异 |
|:---:|:---:|:---:|
| ![脚本列表](docs/screenshots/scripts.png) | ![脚本编辑器](docs/screenshots/script-editor.png) | ![脚本测试](docs/screenshots/script-test.png) |

配置与脚本名称均支持在全窗口编辑器侧栏直接编辑；脚本编辑器同时支持查找替换、诊断悬停提示、一键撤回、历史版本回滚与按订阅动态预览最终配置。

### 系统托盘状态图标

系统托盘图标会根据内核运行状态、系统代理开关、代理模式和 TUN 状态自动切换：

![系统托盘状态图标](docs/screenshots/tray-icons.png)

| 状态 | 配色与表情 | 触发条件 |
| --- | --- | --- |
| 待机 / 默认 | 灰调 · 闭眼浅笑 | 内核未运行，或仅后台运行但未开启系统代理与 TUN |
| 规则模式 | 翠绿 · 开心小开口笑 | 内核运行中，开启系统代理（未开启 TUN）且处于规则模式 |
| 全局模式 | 湛蓝 · 温柔微笑 | 内核运行中，开启系统代理（未开启 TUN）且处于全局模式 |
| 直连模式 | 青蓝 · 半垂眼冷静 | 内核运行中，开启系统代理（未开启 TUN）且处于直连模式 |
| TUN 模式 | 紫罗兰 · 星芒瞳小圆嘴 | 内核运行中且已开启 TUN（优先级高于系统代理模式） |

同时开启系统代理和 TUN 时，关闭 TUN 会直接显示当前代理模式的图标。内核切换期间
Windows 代理保持启用，连接可能短暂中断。如果普通权限内核启动失败，应用会恢复接管前的代理设置。

### 延时测试

| 测试入口 | 如何计时 |
| --- | --- |
| 仪表盘常用网站 | 通过本地混合端口发送 HTTP HEAD 请求，记录收到响应所需的时间。重复测试时可复用连接，切换节点或代理模式后重新建连。 |
| 代理页节点 | 显示 Mihomo 的 `/proxies/{name}/delay` 返回值。单节点与分组测速会合并正在进行的同名节点请求。 |

首次请求可能包含建连和 TLS 握手耗时。比较不同版本时，请使用相同节点、代理模式和测试地址，并分开比较首次测试与重复测试。

### 开机启动

在 **设置 → 启动与行为 → 开机自动启动** 中控制登录启动。启用后，Nyan-Q 只为主程序写入
`Nyan-Q.exe --autostart`。升级会保留任务管理器中主程序已有的禁用状态。
如果 Windows 11 的“启动应用”中出现重复子项，参见 [登录启动项与 Helper 服务](docs/helper-service.md#登录启动项与-helper-服务)。

## TUN 与 Helper 服务

TUN 需要管理员权限，但 Nyan-Q 不再让 GUI 以管理员身份重启。首次开启 TUN 时只安装一次
常驻 Windows 服务 `NyanQHelperService`，之后 GUI 通过命名管道让该服务启动带 TUN 的内核。
关闭 TUN 后内核会切回普通权限运行，服务继续常驻；系统代理仍是当前用户的 Windows
代理设置，不需要管理员权限。

Helper 短暂失联时，Nyan-Q 会自动重连并核验内核状态。若故障持续，请查看应用内的
**日志**页，或按 [Helper 通信故障排查](docs/helper-service.md#通信故障与恢复) 查找日志文件。
安装位置、权限和卸载命令见 [Helper 服务](docs/helper-service.md)。

TUN 设置会合并保留订阅或脚本里的 `tun` 字段：`stack`、`mtu`、`strict-route`、
`route-address`、`route-exclude-address`、`dns-hijack` 扩展、`udp-timeout` 等；`enable`、
`auto-route`、`auto-detect-interface` 和 DNS 劫持的基础项仍由 Nyan-Q 托管。排除地址只接受
IP/CIDR（`inet4/inet6-route-exclude-address` 旧写法会自动合并），无效条目会在启动前报错。
注意：如果订阅没有自带 `dns`，Nyan-Q 会自动注入 fake-ip 配置（其中 `dns.ipv6` 跟随应用内的
IPv6 开关），域名解析结果是 `198.18.x.x`，`route-exclude-address` 只对应用直接连接 IP 的场景
生效；域名流量仍经过 TUN，建议用 `DIRECT` 规则绕过代理。订阅末尾若包含 YAML 文档结束符 `...`
会自动清理，避免托管字段落入第二文档。

```yaml
tun:
  stack: mips
  mtu: 1400
  strict-route: true
  route-exclude-address:
    - 175.45.34.88/32
    - 222.73.105.170/32
```

## 快捷键

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl+1` … `Ctrl+8` | 切换仪表盘 / 代理 / 订阅 / 连接 / 规则 / 日志 / 脚本 / 设置 |
| `Ctrl+,` | 打开设置 |
| `Ctrl+Q` | 退出 Nyan-Q |
| `Ctrl+S` | 保存配置或脚本 |
| `Ctrl+F` / `Ctrl+H` | 查找 / 替换 |
| `F3` / `Shift+F3` | 下一个 / 上一个匹配 |
| `Ctrl+/` | 切换行注释 |
| `Alt+↑` / `Alt+↓` | 移动当前行 |
| `Ctrl+Space` | 代码提示（YAML / 脚本编辑器） |
| `Shift+Alt+F` | 格式化当前文档（YAML / JavaScript） |
| `Ctrl+W` | 关闭编辑器 |

## 数据目录

```text
%LOCALAPPDATA%\Nyan-Q\
```

主要文件：

```text
settings.json      应用设置和窗口位置
profiles/          订阅目录索引和 YAML 配置
scripts/           脚本目录索引、JavaScript 文件、历史版本与运行日志
runtime/           运行时配置和内核日志
updates/           应用内更新下载与校验缓存（启动后自动清理旧版本安装包）
nyan-q.log         应用日志
```

从 0.2.x 升级时，安装包会在文件释放完成后自动运行 `nyanq-migrate.exe`，把
`settings.ini`、`profiles/profiles.json` 和 `scripts/scripts.json` 转换为新版
`settings.json`、`profiles/catalog.json` 和 `scripts/catalog.json`。转换前会把旧元数据
备份到 `migration-backup\<时间戳>\`，旧文件不会删除。便携包没有安装器，替换文件后需在
应用目录手动运行一次 `nyanq-migrate.exe`；自定义数据目录可使用
`nyanq-migrate.exe --data-dir <目录>`。迁移仅覆盖 0.2.x，更早的 `Clash-Q` 目录不会自动处理。
详见 [0.3.x 数据迁移](docs/migration-0.3.md)。

便携模式：在 `Nyan-Q.exe` 同目录放置空文件 `portable.flag`，数据目录改为 `.\data`。
也可以设置环境变量：

```powershell
$env:NYANQ_DATA_DIR = "D:\NyanQData"
.\Nyan-Q.exe
```

## 开发与测试

演示模式：

```powershell
cargo run -p nyanq-app -- --demo
# 或指定页面 / 主题：
cargo run -p nyanq-app -- --demo --page proxies --theme light
```

冒烟测试（需要本地 `third_party\mihomo\mihomo.exe`）：

```powershell
.\target\release\Nyan-Q.exe --smoke-test
```

工作区测试包含本机回环测速、Mihomo 进程监测和隔离注册表测试。首次运行前请先下载测试所需的内核。

```powershell
.\scripts\fetch-deps.ps1
cargo test --workspace --locked
```

`.\scripts\package.ps1 -Installer` 还会在独立进程内把注册表操作重定向到临时测试键，验证重复升级和卸载。需要创建真实托盘图标的交互测试默认跳过。

## 语言支持

编辑器基于 GPUI Kit 内置代码编辑器（tree-sitter 语法高亮）与内部语言插件注册表提供能力，不依赖外部 LSP 进程：

- `yaml`：基于 `saphyr-parser` 的语法诊断（含重复键、未定义锚点、TUN 路由 CIDR 校验）、Mihomo 配置键和枚举值补全。
- `javascript`：基于 QuickJS-ng 编译阶段的语法诊断、缺失 `main` 提示、关键字/内建对象/配置字段补全。

新增语言只需实现 `LanguageProvider`，在 `LanguageRegistry` 中注册一个插件条目，
无需修改编辑器或安装外部运行时。实现位于 [`crates/nyanq-lang/`](crates/nyanq-lang/)，工作区结构如下：

- `crates/nyanq-core`：应用设置、配置存储、顺序保持 YAML DOM、运行时配置合成、系统代理、Mihomo REST API / 进程管理、网络探针与更新校验
- `crates/nyanq-scripting`：QuickJS-ng 沙箱引擎、版本化脚本仓库、远程脚本下载器与合成流水线
- `crates/nyanq-lang`：YAML / JavaScript 诊断、补全与语义校验格式化插件
- `apps/nyanq-service`：纯 Rust 独立 Windows Helper 服务（`nyanq-service.exe`，零外部运行库依赖）
- `apps/nyanq-migrate`：0.2.x 到 0.3.x 的安装期数据/配置迁移器（`nyanq-migrate.exe`）
- `apps/nyanq-app`：基于 GPUI Kit 的桌面主程序、8 个功能页、全窗口编辑器与系统托盘

## 已知限制

- 主要面向 Windows；系统代理和 TUN 为 Windows 实现
- 数据迁移只支持 0.2.x；0.1.x 或 `Clash-Q` 旧目录需要手动导入配置与脚本
- 仅支持 Clash / Mihomo YAML，纯 Base64 节点列表不会自动转换
- TUN 模式首次启用需要安装常驻 Helper 服务并确认一次 UAC；之后启动应用不会再请求 UAC。覆盖更新或卸载时 Nyan Setup 会停止/恢复或删除该服务，详见 [Helper 服务](docs/helper-service.md)
- TUN 的 `route-exclude-address` 只支持 IP/CIDR；域名流量仍会经过 TUN，需要按域名绕过代理时请使用 `DIRECT` 规则
- 界面当前仅提供中文
- 内置语言服务提供语法高亮、语法检查、补全与一键格式化（`Shift+Alt+F`：YAML 结构缩进与注释对齐、JavaScript 缩进/空行整理）；不提供 Prettier 级别的换行/空格重排、重命名等 LSP 高级功能
- 内核版本固定为 `v1.19.33`，升级时更新 `scripts/fetch-deps.ps1` 中的版本与校验和
- JavaScript 覆写会在脚本生效时重新序列化 YAML，原订阅中的注释和自定义排版不会保留；
  字段、值、顺序和未知扩展键会保留
- 顶层网络/控制面字段（混合端口、控制器、secret、TUN 的 `enable`/`auto-route`/
  `auto-detect-interface`/DNS 劫持基础项等）始终由 Nyan-Q 在脚本之后重新应用；TUN 的其余
  可调项会合并保留
- QuickJS 在进程内线程中运行，属于引擎级能力隔离，不是操作系统沙箱；只应导入可信脚本

## 第三方

完整许可证和第三方说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
及 [`licenses/`](licenses/)。项目源代码使用 MIT License，见 [LICENSE](LICENSE)。
